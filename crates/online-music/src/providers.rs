//! Wire protocols rechecked against Lume's music_online_provider and Folia.
//! Only provider-issued media links are accepted. Requested and reported quality stay separate.
use crate::{credentials::{Session,Vault}, *};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use std::collections::{BTreeMap,HashSet};

fn text<'a>(v:&'a Value, paths:&[&str])->Option<&'a str> {
    paths.iter().find_map(|p|v.pointer(p).and_then(Value::as_str).filter(|s|!s.is_empty()))
}
fn number(v:&Value,paths:&[&str])->Option<u64> {
    paths.iter().find_map(|p|v.pointer(p).and_then(|v|v.as_u64().or_else(||v.as_str()?.parse().ok())))
}
fn array<'a>(v:&'a Value,paths:&[&str])->Result<&'a Vec<Value>,Error> {
    paths.iter().find_map(|p|v.pointer(p).and_then(Value::as_array)).ok_or(error(Code::Contract,"provider-list"))
}
fn token(s:&str)->bool { !s.is_empty()&&s.len()<=128&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-')) }
fn id<'a>(raw:&'a str,provider:&str)->Result<&'a str,Error> {
    let prefix=if provider=="qq-native"{"qq:"}else{"kugou:"};
    let id=raw.strip_prefix(prefix).ok_or(error(Code::Contract,"provider-id"))?;
    if !token(id)||(provider=="kugou-native"&&(id.len()!=32||!id.bytes().all(|b|b.is_ascii_hexdigit()))) {
        return Err(error(Code::Contract,"provider-id"));
    }
    Ok(id)
}
fn session(c:&Client,required:bool)->Result<Option<Session>,Error> {
    match &c.config.credential_store {
        Some(p)=>Ok(Some(Vault::open(p)?.load(&c.config.provider)?.1)),
        None if required=>Err(error(Code::Unauthorized,"platform-session-required")),
        None=>Ok(None),
    }
}
fn route(c:&Client,path:&str)->Result<Url,Error> {
    Url::parse(&(c.config.gateway_url.trim_end_matches('/').to_owned()+path)).map_err(|_|error(Code::Config,"provider-origin"))
}
fn exchange(c:&Client,path:&str,params:&BTreeMap<String,String>,headers:&[(&str,String)],body:Option<&Value>,cancel:&Cancel)->Result<Value,Error> {
    let mut url=route(c,path)?;
    for (k,v) in params {url.query_pairs_mut().append_pair(k,v);}
    let bytes=body.map(serde_json::to_vec).transpose().map_err(|_|error(Code::Contract,"request-json"))?.unwrap_or_default();
    let r=http::request(&url,if body.is_some(){"POST"}else{"GET"},headers,&bytes,1024*1024,c.config.timeout_ms,cancel)?;
    status(r.status,"provider-http")?;
    harbor_account_core::strict_json::parse(&r.bytes,1024*1024).map_err(|_|error(Code::Contract,"provider-json"))
}
fn qq(c:&Client,module:&str,method:&str,param:Value,comm:Value,s:Option<&Session>,key:&str,cancel:&Cancel)->Result<Value,Error> {
    let cookie=s.map(|s|format!("uin={0}; qqmusic_uin={0}; qm_keyst={1}; qqmusic_key={1}",s.subject,s.secret)).unwrap_or_default();
    let body=json!({"comm":comm,key:{"module":module,"method":method,"param":param}});
    let v=exchange(c,"/cgi-bin/musicu.fcg",&BTreeMap::new(),&[("Content-Type","application/json".into()),("Referer","https://y.qq.com/".into()),("Cookie",cookie)],Some(&body),cancel)?;
    for obj in [&v,&v[key]] {
        let code=obj["code"].as_i64().ok_or(error(Code::Contract,"qq-code"))?;
        if code!=0 {return Err(error(match code {1000|104009|104013|104400|104401=>Code::Expired,2001=>Code::RateLimited,_=>Code::Unavailable},"qq-code"));}
    }
    if !v[key]["data"].is_object(){return Err(error(Code::Contract,"qq-data"));}
    Ok(v[key]["data"].clone())
}
fn comm(s:Option<&Session>)->Value {
    let mut v=s.and_then(|s|s.device.get("comm")).filter(|v|v.is_object()).cloned().unwrap_or(json!({"ct":24,"cv":0,"format":"json"}));
    v["uin"]=json!(s.map(|s|s.subject.as_str()).unwrap_or("0"));
    if let Some(s)=s{v["authst"]=json!(s.secret);v["qq"]=json!(s.subject);}
    v
}

// KuGouMusicApi 1.5.1 request/helper: sorted key=value MD5 signature and signKey.
// The request signature is independent of platform account authorization.
#[cfg(windows)]
pub(crate) fn md5(bytes:&[u8])->Result<String,Error> {
    use windows_sys::Win32::Security::Cryptography::*;
    unsafe {
        let mut alg=std::ptr::null_mut();
        if BCryptOpenAlgorithmProvider(&mut alg,BCRYPT_MD5_ALGORITHM,std::ptr::null(),0)<0{return Err(error(Code::Config,"md5-provider"));}
        let mut hash=std::ptr::null_mut();
        if BCryptCreateHash(alg,&mut hash,std::ptr::null_mut(),0,std::ptr::null(),0,0)<0 {
            BCryptCloseAlgorithmProvider(alg,0);return Err(error(Code::Config,"md5-create"));
        }
        let mut out=[0u8;16];
        let ok=BCryptHashData(hash,bytes.as_ptr(),bytes.len() as u32,0)>=0 && BCryptFinishHash(hash,out.as_mut_ptr(),16,0)>=0;
        BCryptDestroyHash(hash);BCryptCloseAlgorithmProvider(alg,0);
        if !ok{return Err(error(Code::Config,"md5-hash"));}
        Ok(out.iter().map(|b|format!("{b:02x}")).collect())
    }
}
#[cfg(not(windows))]
pub(crate) fn md5(_:&[u8])->Result<String,Error>{Err(error(Code::Config,"Windows-CNG-required"))}
fn kg(c:&Client,path:&str,mut p:BTreeMap<String,String>,router:&str,s:Option<&Session>,cancel:&Cancel)->Result<Value,Error> {
    let mid=s.and_then(|s|s.device["mid"].as_str()).unwrap_or("0");
    let dfid=s.and_then(|s|s.device["dfid"].as_str()).unwrap_or("-");
    if mid.len()>39||!mid.bytes().all(|b|b.is_ascii_hexdigit()||b==b'-')||dfid.len()>256||dfid.chars().any(|c|c.is_control()){return Err(error(Code::Contract,"kugou-device"));}
    p.insert("mid".into(),mid.into());p.insert("dfid".into(),dfid.into());p.insert("uuid".into(),"-".into());
    p.insert("appid".into(),"3116".into());p.insert("clientver".into(),"11440".into());p.insert("clienttime".into(),now().to_string());
    if let Some(s)=s {p.insert("token".into(),s.secret.clone());p.insert("userid".into(),s.subject.clone());}
    if path=="/v5/url" {
        let hash=p.get("hash").ok_or(error(Code::Contract,"kugou-hash"))?;
        p.insert("key".into(),md5(format!("{hash}185672dd44712f60bb1736df5a377e823116{mid}{}",s.map(|s|s.subject.as_str()).unwrap_or("0")).as_bytes())?);
    }
    let salt="LnT6xpN3khm36zse0QzvmgTZ3waWdRSA";
    let signed=format!("{salt}{}{salt}",p.iter().map(|(k,v)|format!("{k}={v}")).collect::<String>());
    p.insert("signature".into(),md5(signed.as_bytes())?);
    let v=exchange(c,path,&p,&[("User-Agent","Android15-1070-11083-46-0-DiscoveryDRADProtocol-wifi".into()),("x-router",router.into()),("mid",mid.into()),("dfid",dfid.into()),("kg-rc","1".into()),("kg-rec","1".into()),("kg-thash","5d816a0".into()),("kg-rf","B9EDA08A64250DEFFBCADDEE00F8F25F".into())],None,cancel)?;
    let code=number(&v,&["/error_code","/errcode"]).unwrap_or(0);
    if code!=0||number(&v,&["/status"])==Some(0) {
        return Err(error(match code {20010|20011|1002|1003=>Code::Expired,20028|20029=>Code::Entitlement,429=>Code::RateLimited,_=>Code::Unavailable},"kugou-code"));
    }
    Ok(v)
}
fn kg_anonymous_search(c:&Client,query:&str,offset:u32,limit:u32,cancel:&Cancel)->Result<Value,Error>{
    let millis=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let mid=md5(millis.to_string().as_bytes())?;
    let mut p=BTreeMap::from([("sorttype".into(),"0".into()),("keyword".into(),query.trim().into()),("pagesize".into(),limit.to_string()),("page".into(),(offset/limit+1).to_string()),("userid".into(),"0".into()),("appid".into(),"3116".into()),("token".into(),"".into()),("clienttime".into(),(millis/1000).to_string()),("iscorrection".into(),"1".into()),("uuid".into(),"-".into()),("mid".into(),mid.clone()),("dfid".into(),"-".into()),("clientver".into(),"11070".into()),("platform".into(),"AndroidFilter".into())]);
    let salt="LnT6xpN3khm36zse0QzvmgTZ3waWdRSA";
    p.insert("signature".into(),md5(format!("{salt}{}{salt}",p.iter().map(|(k,v)|format!("{k}={v}")).collect::<String>()).as_bytes())?);
    let v=exchange(c,"/v2/search/song",&p,&[("User-Agent","Android14-1070-11070-201-0-SearchSong-wifi".into()),("KG-Rec","1".into()),("KG-RC","1".into()),("KG-CLIENTTIMEMS",millis.to_string()),("mid",mid),("x-router","complexsearch.kugou.com".into())],None,cancel)?;
    let code=number(&v,&["/error_code","/errcode"]).unwrap_or(0);
    if !matches!(code,0|200)||number(&v,&["/status"])==Some(0){return Err(error(if code==429{Code::RateLimited}else{Code::Unavailable},"kugou-anonymous-code"));}Ok(v)
}
pub(crate) fn search(c:&Client,query:&str,offset:u32,limit:u32,cancel:&Cancel)->Result<Search,Error> {
    cancel.check()?;
    if offset%limit!=0{return Err(error(Code::Config,"page-alignment"));}
    let s=session(c,false)?;
    let (v,rows,total)=if c.config.provider=="qq-native" {
        let v=qq(c,"music.search.SearchCgiService","DoSearchForQQMusicDesktop",json!({"search_type":0,"query":query.trim(),"page_num":offset/limit+1,"num_per_page":limit,"sin":offset,"grp":1}),comm(s.as_ref()),s.as_ref(),"req_0",cancel)?;
        let rows=array(&v,&["/body/item_song","/body/song/list"] )?.clone();
        let total=number(&v,&["/meta/sum","/total","/totalNum"]).ok_or(error(Code::Contract,"qq-total"))?;(v,rows,total)
    } else {
        let p=BTreeMap::from([("albumhide".into(),"0".into()),("iscorrection".into(),"1".into()),("keyword".into(),query.trim().into()),("nocollect".into(),"0".into()),("page".into(),(offset/limit+1).to_string()),("pagesize".into(),limit.to_string()),("platform".into(),"AndroidFilter".into())]);
        let v=if s.is_some(){kg(c,"/v3/search/song",p,"complexsearch.kugou.com",s.as_ref(),cancel)?}else{kg_anonymous_search(c,query,offset,limit,cancel)?};
        let rows=array(&v,&["/data/lists","/data/info","/data/list","/data/songs"] )?.clone();
        let total=number(&v,&["/data/total"]).ok_or(error(Code::Contract,"kugou-total"))?;(v,rows,total)
    };
    let _=v;
    if rows.len()>limit as usize || (total==0&&!rows.is_empty()){return Err(error(Code::Contract,"search-limit"));}
    let qq=c.config.provider=="qq-native";let mut tracks=Vec::new();let mut seen=HashSet::new();
    for row in rows {
        let raw=text(&row,if qq{&["/mid","/songmid"]}else{&["/FileHash","/fileHash","/hash","/Hash"]}).ok_or(error(Code::Contract,"track-id"))?;
        let raw=if qq{raw.to_owned()}else{raw.to_ascii_lowercase()};
        let full=format!("{}:{raw}",if qq{"qq"}else{"kugou"});id(&full,&c.config.provider)?;
        if !seen.insert(full.clone()){return Err(error(Code::Contract,"duplicate-id"));}
        let title=text(&row,if qq{&["/title","/name","/songname"]}else{&["/SongName","/songname","/FileName"]}).ok_or(error(Code::Contract,"track-title"))?;
        let title=bounded_text(&json!(title))?;
        let artists=row.get("singer").or_else(||row.get("Singers")).and_then(Value::as_array).map(|a|a.iter().filter_map(|s|text(s,&["/name","/Name"])).collect::<Vec<_>>().join(" / ")).unwrap_or_else(||text(&row,&["/SingerName","/singername"]).unwrap_or("").into());
        let album=text(&row,&["/album/name","/AlbumName","/album_name"]).unwrap_or("");
        if artists.len()>1024||album.len()>1024||artists.chars().chain(album.chars()).any(|c|c.is_control()){return Err(error(Code::Contract,"track-text"));}
        let duration=number(&row,if qq{&["/interval","/duration"]}else{&["/Duration","/duration","/timelen"]}).ok_or(error(Code::Contract,"track-duration"))?;
        let ms=if qq||duration<10000{duration.checked_mul(1000)}else{Some(duration)}.filter(|n|*n<=86400000).ok_or(error(Code::Contract,"track-duration"))?;
        tracks.push(Track{id:full,title,artists,album:album.into(),duration_ms:ms});
    }
    Ok(Search{tracks,total,offset})
}
fn grade(s:&str)->Option<Quality> {
    if s.starts_with("RS01"){Some(Quality::Hires)}else if s.starts_with("F000")||s.starts_with("A000"){Some(Quality::Lossless)}else if s.starts_with("M800"){Some(Quality::High)}else if s.starts_with("C400")||s.starts_with("M500"){Some(Quality::Standard)}else{None}
}
fn tiers(q:Quality)->Result<Vec<Quality>,Error> {
    if !Quality::for_provider("qq-native")?.contains(&q){return Err(error(Code::Provider,"provider-quality"));}
    Ok(match q {Quality::Hires=>vec![q,Quality::Lossless,Quality::High,Quality::Standard],Quality::Lossless=>vec![q,Quality::High,Quality::Standard],Quality::High=>vec![q,Quality::Standard],Quality::Standard=>vec![q],_=>return Err(error(Code::Provider,"provider-quality"))})
}
fn accepted(c:&Client,requested:Quality,actual:Quality)->Result<(),Error> {
    if requested!=actual&&!c.config.allow_quality_fallback{return Err(error(Code::Entitlement,"quality-not-granted"));}Ok(())
}
fn kg_reported_quality(d:&Value)->Result<Quality,Error>{
    if let Some(level)=text(d,&["/level"]){if let Ok(q)=Quality::parse(level){if matches!(q,Quality::Standard|Quality::High|Quality::Lossless|Quality::Hires){return Ok(q);}}}
    if let Some(q)=text(d,&["/quality"]){return match q{"high"|"hires"=>Ok(Quality::Hires),"flac"|"lossless"=>Ok(Quality::Lossless),"320"|"highquality"|"exhigh"=>Ok(Quality::High),"128"|"standard"=>Ok(Quality::Standard),_=>Err(error(Code::Contract,"kugou-quality"))};}
    if let Some(format)=text(d,&["/type","/format","/extname","/extName"]){
        if matches!(format.to_ascii_lowercase().as_str(),"flac"|"ape"|"wav"){
            let rate=number(d,&["/sr","/sample_rate","/sampleRate"]).unwrap_or(0);
            let depth=number(d,&["/bit_depth","/bitDepth"]).unwrap_or(0);
            return Ok(if rate>=96000||depth>16{Quality::Hires}else{Quality::Lossless});
        }
    }
    if let Some(mut br)=number(d,&["/br","/bitrate","/bitRate"]).filter(|n|*n>0){if br<=1000{br*=1000;}if br<=320000{return Ok(if br>128000{Quality::High}else{Quality::Standard});}}
    Err(error(Code::Contract,"kugou-quality-unreported"))
}
fn kugou_url_candidates(value:&Value)->Vec<String>{
    fn append(raw:&str,out:&mut Vec<String>){
        let mut start=0;
        for (index,_) in raw.match_indices(','){
            let next=raw[index+1..].trim_start();
            if next.starts_with("http://")||next.starts_with("https://"){
                let candidate=raw[start..index].trim();
                if !candidate.is_empty(){out.push(candidate.to_owned());}
                start=index+1;
            }
        }
        let candidate=raw[start..].trim();
        if !candidate.is_empty(){out.push(candidate.to_owned());}
    }
    let mut out=Vec::new();
    match value {
        Value::String(raw)=>append(raw,&mut out),
        Value::Array(values)=>for value in values{if let Some(raw)=value.as_str(){append(raw,&mut out);}},
        _=>(),
    }
    out
}
pub(crate) fn resolve(c:&Client,raw:&str,quality:Quality,cancel:&Cancel)->Result<Resolved,Error> {
    let raw=id(raw,&c.config.provider)?;let mut levels=tiers(quality)?;
    if !c.config.allow_quality_fallback{levels.truncate(1);}
    if c.config.provider=="qq-native" {
        let s=session(c,true)?.unwrap();let mut device=comm(Some(&s));
        let detail=qq(c,"music.pf_song_detail_svr","get_song_detail_yqq",json!({"song_mid":raw}),device.clone(),Some(&s),"req_0",cancel)?;
        let track=&detail["track_info"];
        if text(track,&["/mid","/songmid"])!=Some(raw){return Err(error(Code::Contract,"qq-detail-id"));}
        let mid=text(track,&["/file/media_mid","/file/mediaMid"]).unwrap_or(raw);
        if !token(mid){return Err(error(Code::Contract,"qq-media-mid"));}
        // Supplied platform device identity is retained. GetSession is refreshed in memory.
        let sess=qq(c,"music.getSession.session","GetSession",json!({"uid":device["uid"].as_str().unwrap_or(""),"vkey":0,"caller":0}),device.clone(),Some(&s),"req_0",cancel)?;
        for k in ["uid","sid"] {
            let t=text(&sess,&[&format!("/session/{k}")]).ok_or(error(Code::Contract,"qq-device-session"))?;
            if !token(t){return Err(error(Code::Contract,"qq-device-session"));}device[k]=json!(t);
        }
        device["ct"]=json!(19);device["tmeLoginType"]=json!(if s.secret.starts_with("W_X"){1}else{2});
        let mut filenames=Vec::new();
        for q in &levels {
            let (prefix,ext,key)=match q {Quality::Hires=>("RS01","flac","size_hires"),Quality::Lossless=>("F000","flac","size_flac"),Quality::High=>("M800","mp3","size_320mp3"),_=>("C400","m4a","")};
            if !key.is_empty()&&track["file"].get(key).and_then(Value::as_u64)==Some(0){continue;}
            filenames.push(format!("{prefix}{mid}.{ext}"));
            if *q==Quality::Standard{filenames.push(format!("M500{mid}.mp3"));}
        }
        if filenames.is_empty(){return Err(error(Code::Unavailable,"qq-format-absent"));}
        let guid=harbor_account_core::crypto::random(4).map_err(|_|error(Code::Config,"random"))?;
        let v=qq(c,"vkey.GetVkeyServer","CgiGetVkey",json!({"uin":s.subject,"filename":filenames,"guid":u32::from_le_bytes(guid.try_into().unwrap()).to_string(),"songmid":vec![raw;filenames.len()],"songtype":vec![0;filenames.len()],"loginflag":1,"platform":"20"}),device,Some(&s),"req_0",cancel)?;
        let retcode=number(&v,&["/retcode"]).unwrap_or(0);
        if matches!(retcode,104009|104013){return Err(error(Code::Expired,"qq-vkey"));}
        if retcode!=0{return Err(error(Code::Unavailable,"qq-vkey"));}
        let rows=array(&v,&["/midurlinfo"])?;if rows.len()>16{return Err(error(Code::Contract,"qq-vkey-limit"));}
        for q in levels {
            for row in rows {
                let result=number(row,&["/result"]).unwrap_or(0);
                if matches!(result,104009|104013){return Err(error(Code::Expired,"qq-vkey"));}
                if result!=0{continue;}
                if text(row,&["/songmid"]).is_some_and(|s|s!=raw){return Err(error(Code::Contract,"qq-vkey-id"));}
                let Some(path)=text(row,&["/purl"]) else {continue;};
                let filename=path.rsplit('/').next().unwrap_or(path).split('?').next().unwrap_or("");
                let Some(actual)=grade(filename) else {continue;};if actual!=q{continue;}
                accepted(c,quality,actual)?;
                let address=if path.contains("://"){path.to_owned()}else{
                    if path.starts_with('/')||path.contains("..")||path.contains(['\\','@','#','\r','\n']){return Err(error(Code::Contract,"qq-media-path"));}
                    let base=array(&v,&["/sip"])?.first().and_then(Value::as_str).ok_or(error(Code::Contract,"qq-sip"))?;
                    format!("{}/{path}",base.trim_end_matches('/'))
                };
                let url=c.config.media_url(&address)?;
                return Ok(Resolved{url,requested:quality,actual,expires_at:now()+300,extension:if filename.ends_with(".flac"){"flac"}else if filename.ends_with(".m4a"){"m4a"}else{"mp3"},size:None});
            }
        }
        Err(error(Code::Entitlement,"qq-no-full-song-url"))
    } else {
        let s=session(c,false)?;
        let mut media_error=None;
        for q in levels {
            cancel.check()?;
            let wire=match q{Quality::Hires=>"high",Quality::Lossless=>"flac",Quality::High=>"320",_=>"128"};
            let p=BTreeMap::from([("album_id".into(),"0".into()),("album_audio_id".into(),"0".into()),("area_code".into(),"1".into()),("hash".into(),raw.to_ascii_lowercase()),("quality".into(),wire.into()),("version".into(),"11436".into()),("behavior".into(),"play".into()),("pid".into(),"411".into()),("cmd".into(),"26".into()),("pidversion".into(),"3001".into()),("IsFreePart".into(),"0".into()),("cdnBackup".into(),"1".into()),("page_id".into(),"967177915".into()),("ppage_id".into(),"356753938,823673182,967485191".into()),("ssa_flag".into(),"is_fromtrack".into()),("kcard".into(),"0".into()),("module".into(),"".into())]);
            let v=kg(c,"/v5/url",p,"trackercdn.kugou.com",s.as_ref(),cancel)?;
            let d=if v["data"].is_object(){&v["data"]}else if v["data"].is_array(){v["data"].get(0).ok_or(error(Code::Contract,"kugou-data"))?}else{&v};
            if ["is_free_part","isFreePart"].iter().any(|k|d[k]==json!(1)||d[k]==json!(true)){return Err(error(Code::PreviewOnly,"kugou-preview"));}
            let value=d.get("play_url").or_else(||d.get("playUrl")).or_else(||d.get("url"));
            let candidates=value.map(kugou_url_candidates).unwrap_or_default();
            if candidates.is_empty(){continue;}
            let actual=kg_reported_quality(d)?;
            accepted(c,quality,actual)?;
            for address in candidates {
                cancel.check()?;
                match c.config.media_url(&address){
                    Ok(url)=>{
                        let extension=if matches!(actual,Quality::Hires|Quality::Lossless){"flac"}else{"mp3"};
                        return Ok(Resolved{url,requested:quality,actual,expires_at:now()+number(d,&["/expire","/expi"]).filter(|n|*n>0&&*n<=604800).unwrap_or(300),extension,size:number(d,&["/fileSize","/filesize","/size"])});
                    }
                    Err(e)=>media_error=Some(e),
                }
            }
        }
        if let Some(e)=media_error{return Err(e);}
        Err(error(Code::Entitlement,"kugou-no-full-song-url"))
    }
}
pub(crate) fn lyrics(c:&Client,raw:&str,cancel:&Cancel)->Result<Option<Document>,Error> {
    let raw=id(raw,&c.config.provider)?;
    if c.config.provider=="qq-native" {
        let v=qq(c,"music.musichallSong.PlayLyricInfo","GetPlayLyricInfo",json!({"songMID":raw}),json!({"ct":24,"cv":0,"format":"json","uin":0}),None,"request",cancel)?;
        let Some(raw)=text(&v,&["/lyric"]) else {return Ok(None);};
        let data=STANDARD.decode(raw).map_err(|_|error(Code::Lyrics,"qq-base64"))?;
        let mut doc=if number(&v,&["/crypt"])==Some(1){Document::qrc_encrypted(&data)}else{Document::parse(if data.starts_with(b"<")||data.starts_with(b"[0,"){Format::Qrc}else{Format::Lrc},&data)}.map_err(|_|error(Code::Lyrics,"qq-lyrics"))?;
        if let Some(t)=text(&v,&["/trans"]) {
            let bytes=STANDARD.decode(t).map_err(|_|error(Code::Lyrics,"qq-trans-base64"))?;
            let lrc=harbor_music_lyrics::Lyrics::parse(&bytes).map_err(|_|error(Code::Lyrics,"qq-translation"))?;
            for line in &mut doc.lines {line.translation=lrc.cues().iter().find(|l|l.start_ms().max(0) as u64==line.start_ms).map(|l|l.text().to_owned());}
        }
        Ok(Some(doc))
    } else {
        // Public hash candidate endpoint is the exact native fallback; it needs no account token.
        let url=if c.config.allow_loopback_http {route(c,"/lyrics/search")?}else{Url::parse("https://krcs.kugou.com/search").unwrap()};
        let mut url=url;for (k,v) in [("ver","1"),("man","yes"),("client","mobi"),("keyword",""),("duration",""),("hash",raw)]{url.query_pairs_mut().append_pair(k,v);}
        let r=http::get(&url,1024*1024,c.config.timeout_ms,cancel)?;status(r.status,"kugou-lyric-search")?;
        let v:Value=serde_json::from_slice(&r.bytes).map_err(|_|error(Code::Contract,"lyric-candidates"))?;
        let rows=array(&v,&["/candidates"])?;if rows.is_empty(){return Ok(None);}
        if rows.len()>100{return Err(error(Code::Contract,"lyric-candidate-limit"));}
        let lyric=number(&rows[0],&["/id"]).map(|n|n.to_string()).or_else(||text(&rows[0],&["/id"]).map(str::to_owned)).ok_or(error(Code::Contract,"lyric-id"))?;
        let key=text(&rows[0],&["/accesskey"]).ok_or(error(Code::Contract,"lyric-accesskey"))?;
        if !token(&lyric)||!token(key){return Err(error(Code::Contract,"lyric-candidate"));}
        let mut url=if c.config.allow_loopback_http {route(c,"/lyrics/download")?}else{Url::parse("https://lyrics.kugou.com/download").unwrap()};
        for (k,v) in [("ver","1"),("client","android"),("id",lyric.as_str()),("accesskey",key),("fmt","krc"),("charset","utf8")]{url.query_pairs_mut().append_pair(k,v);}
        let r=http::get(&url,2*1024*1024,c.config.timeout_ms,cancel)?;status(r.status,"kugou-lyric-download")?;
        let v:Value=serde_json::from_slice(&r.bytes).map_err(|_|error(Code::Contract,"lyric-download"))?;
        let bytes=STANDARD.decode(text(&v,&["/content"]).ok_or(error(Code::Contract,"lyric-content"))?).map_err(|_|error(Code::Lyrics,"krc-base64"))?;
        Document::parse(if bytes.starts_with(b"krc"){Format::Krc}else{Format::Lrc},&bytes).map(Some).map_err(|_|error(Code::Lyrics,"kugou-lyrics"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn native_id_and_tier_contracts(){
        assert!(id("qq:abc123","qq-native").is_ok());assert!(id("kugou:abc","kugou-native").is_err());
        assert!(id("qq:../abc","qq-native").is_err());assert!(tiers(Quality::Sky).is_err());
        assert_eq!(grade("RS01owned.flac"),Some(Quality::Hires));
        assert_eq!(grade("F000owned.flac"),Some(Quality::Lossless));
        assert_eq!(grade("A000owned.flac"),Some(Quality::Lossless));
    }
    #[test] #[cfg(windows)] fn cng_md5_rfc1321(){assert_eq!(md5(b"abc").unwrap(),"900150983cd24fb0d6963f7d28e17f72");}
    #[test] fn quality_uses_response_metadata_never_requested_tier(){
        assert_eq!(kg_reported_quality(&json!({"extName":"flac","sampleRate":96000})).unwrap(),Quality::Hires);
        assert_eq!(kg_reported_quality(&json!({"format":"flac","sr":44100})).unwrap(),Quality::Lossless);
        assert_eq!(kg_reported_quality(&json!({"bitRate":320})).unwrap(),Quality::High);
        assert_eq!(kg_reported_quality(&json!({"url":"owned.flac"})).unwrap_err().code,Code::Contract);
    }
    #[test] fn kugou_response_url_candidates_match_native_fallback_order(){
        assert_eq!(kugou_url_candidates(&json!(["  https://a.example/one  ","https://b.example/two, https://c.example/three"])),vec!["https://a.example/one","https://b.example/two","https://c.example/three"]);
        assert!(kugou_url_candidates(&json!({"url":"not-a-url"})).is_empty());
    }
}
