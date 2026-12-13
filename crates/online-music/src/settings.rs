use crate::*;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all="lowercase")]
pub enum Mode { #[default] Prefetch, Stream }
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub version:u32,
    pub providers:Vec<Config>,
    pub default_provider:String,
    #[serde(default)] pub playback:Mode,
}
impl Settings {
    pub fn load(path:&Path)->Result<Self,Error> {
        let bytes=harbor_account_core::storage::read_bounded(path,65536).map_err(|_|error(Code::Config,"settings-read"))?;
        let v=harbor_account_core::strict_json::parse(&bytes,65536).map_err(|_|error(Code::Config,"settings-json"))?;
        if v["version"].as_u64()==Some(1) {
            let c=Config::load(path)?;
            return Ok(Self{version:2,default_provider:c.provider.clone(),providers:vec![c],playback:Mode::Prefetch});
        }
        if v["version"].as_u64()!=Some(2){return Err(error(Code::Version,"settings"));}
        let s:Self=serde_json::from_value(v).map_err(|_|error(Code::Config,"settings-fields"))?;
        if s.providers.is_empty()||s.providers.len()>3{return Err(error(Code::Config,"provider-count"));}
        let mut names=std::collections::HashSet::new();
        for c in &s.providers{c.validate()?;if !names.insert(&c.provider){return Err(error(Code::Config,"duplicate-provider"));}}
        if !names.contains(&s.default_provider){return Err(error(Code::Config,"default-provider"));}Ok(s)
    }
    pub fn client(&self,provider:&str)->Result<Client,Error> {
        Client::new(self.providers.iter().find(|p|p.provider==provider).ok_or(error(Code::Provider,"unconfigured-provider"))?.clone())
    }
}
