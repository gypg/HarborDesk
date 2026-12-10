from __future__ import annotations
import argparse, hashlib, json, re, struct
from pathlib import Path

MAGIC=b'HARBALM1'; VERSION=1
SECTIONS={1:'string_pool',2:'string_offsets',3:'lunar_days',4:'lunar_details',5:'festival_spans',6:'festival_items',7:'holidays',8:'almanac_days',9:'almanac_list_spans',10:'almanac_items',11:'almanac_day_lists',12:'direction_stems',13:'directions'}

def sha(data:bytes)->str: return hashlib.sha256(data).hexdigest()
def read_utf8(p:Path)->str: return p.read_text(encoding='utf-8')
def body(text:str,name:str)->str:
    m=re.search(r'\b'+re.escape(name)+r'\s*\[\]\s*=\s*(.*?);',text,re.S)
    if not m: raise ValueError(f'missing C++ table {name}')
    return m.group(1)
def nums(text:str,name:str)->list[int]:
    s=body(text,name)
    return [int(x) for x in re.findall(r'(?<![A-Za-z_])\d+',s)]
def pairs(text:str,name:str)->list[tuple[int,int]]:
    return [tuple(map(int,m)) for m in re.findall(r'\{\s*(\d+)\s*,\s*(\d+)\s*\}',body(text,name))]
def tuples(text:str,name:str,n:int)->list[tuple[int,...]]:
    rows=[]
    for match in re.finditer(r'\{([^{}]+)\}',body(text,name)):
        vals=tuple(map(int,re.findall(r'\d+',match.group(1))))
        if len(vals)==n: rows.append(vals)
    return rows
def cpp_pool(text:str,name:str)->bytes:
    chunks=re.findall(r'"((?:\\.|[^"\\])*)"',body(text,name))
    out=bytearray()
    for s in chunks:
        i=0
        while i<len(s):
            if s[i]!='\\': out.extend(s[i].encode('utf-8')); i+=1; continue
            i+=1
            if i>=len(s): raise ValueError('trailing slash in C++ string')
            if s[i] in '01234567':
                j=i
                while j<len(s) and j<i+3 and s[j] in '01234567': j+=1
                out.append(int(s[i:j],8)); i=j
            else:
                mapping={'n':10,'r':13,'t':9,'0':0,'\\':92,'"':34}
                if s[i] not in mapping: raise ValueError(f'unsupported escape \\{s[i]}')
                out.append(mapping[s[i]]); i+=1
    return bytes(out)
def check_manifest(core:Path, stem:str, incname:str, inc:bytes):
    manifest=json.loads(read_utf8(core/f'{stem}.sources.json'))
    expected=manifest.get('generatedSourceSha256') or manifest.get('storage',{}).get('generatedSourceSha256')
    if sha(inc)!=expected: raise ValueError(f'{incname} sha256 differs from checked-in provenance manifest: {sha(inc)} != {expected}')
    return manifest

def encode_u16(values): return struct.pack('<'+'H'*len(values),*values)
def encode_u32(values): return struct.pack('<'+'I'*len(values),*values)
def encode_pairs(rows,fmt='I'): return b''.join(struct.pack('<'+fmt+fmt,*row) for row in rows)

def main():
    ap=argparse.ArgumentParser()
    ap.add_argument('--source-root',required=True,type=Path,help='native-rebuild directory from the read-only Lume source checkout')
    ap.add_argument('--output',type=Path,default=Path(__file__).resolve().parents[1]/'data/almanac.bin')
    ap.add_argument('--manifest',type=Path,default=Path(__file__).resolve().parents[1]/'data/manifest.json')
    a=ap.parse_args(); root=a.source_root.resolve()
    aldir=root/'core/almanac'; caldir=root/'core/calendar'
    af=(aldir/'almanac_data.inc').read_bytes(); lf=(caldir/'lunar_data.inc').read_bytes(); df=(aldir/'almanac_directions.inc').read_bytes()
    am=check_manifest(aldir,'almanac_data','almanac_data.inc',af); lm=check_manifest(caldir,'lunar_data','lunar_data.inc',lf)
    dm=json.loads(read_utf8(aldir/'almanac_directions.sources.json'))
    if sha(df)!=dm.get('generatedSourceSha256'): raise ValueError('direction source differs from its provenance manifest')
    at=af.decode('utf-8'); lt=lf.decode('utf-8'); dt=df.decode('utf-8')

    a_pool=cpp_pool(at,'kStrings'); a_offsets=nums(at,'kOffsets'); years=nums(at,'kYears'); cycles=nums(at,'kCycles')
    a_items=nums(at,'kItems'); a_spans=pairs(at,'kLists'); dcycles=nums(at,'kDayCycles'); dlists=nums(at,'kDayLists')
    if len(dcycles)!=73414*3 or len(dlists)!=73414*2: raise ValueError('almanac day arrays have unexpected length')
    if len(a_pool)<max(a_offsets,default=0): raise ValueError('bad almanac string offsets')
    # Convert the original C++ string-pool offsets into stable string IDs.
    strings=[]
    for off in a_offsets:
        end=a_pool.find(b'\0',off)
        if end<0: raise ValueError('unterminated almanac string')
        strings.append(a_pool[off:end].decode('utf-8'))
    string_ids={s:i for i,s in enumerate(strings)}
    def astring(index): return a_pool[a_offsets[index]:a_pool.find(b'\0',a_offsets[index])].decode('utf-8')
    # The lunar and almanac pools have separate index spaces; merge by text.
    l_offsets=nums(lt,'kStringOffsets'); l_pool=cpp_pool(lt,'kStringPool')
    for off in l_offsets:
        end=l_pool.find(b'\0',off)
        if end<0: raise ValueError('unterminated lunar string')
        s=l_pool[off:end].decode('utf-8')
        if s not in string_ids: string_ids[s]=len(strings); strings.append(s)
    direction_values=[]
    for match in re.finditer(r'\{u8"([^"\\]*)",\{([^{}]+)\}\}',df.decode('utf-8')):
        stem=match.group(1); vals=re.findall(r'u8"([^"\\]*)"',match.group(2))
        if len(vals)!=4: raise ValueError('direction row should contain four direction labels')
        direction_values.append((stem,*vals))
        for value in (stem,*vals):
            if value not in string_ids: string_ids[value]=len(strings); strings.append(value)
    if len(direction_values)!=10: raise ValueError('expected ten day-stem direction rows')
    # Canonical merged pool is sorted only by first appearance (almanac then lunar).
    pool=bytearray(); offsets=[]
    for s in strings:
        offsets.append(len(pool)); pool.extend(s.encode('utf-8')); pool.append(0)
    def sid(s): return string_ids[s]
    def aid(index): return sid(astring(index))
    def lid(index):
        off=l_offsets[index]; end=l_pool.find(b'\0',off)
        return sid(l_pool[off:end].decode('utf-8'))

    if any(value > 255 for value in dcycles): raise ValueError('day cycle reference exceeds uint8 range')
    day_spans=[(off,count) for off,count in a_spans]
    # map activity list item indices from the source's kItems through the source text pool
    almanac_items=[aid(x) for x in a_items]
    # lunar records retain source order, but all strings map into merged dictionary
    lunar_days=nums(lt,'kDays'); details=tuples(lt,'kDetails',5); fspans=pairs(lt,'kFestivalLists'); fitems=nums(lt,'kFestivalItems'); holidays=tuples(lt,'kHolidays',2)
    if len(lunar_days)!=73414 or len(details)!=int(lm['counts']['details']): raise ValueError('lunar table count mismatch')
    lunar_details=[]
    for label,lunar_date,fest,term,holiday in details:
        lunar_details.extend((lid(label),lid(lunar_date),fest,lid(term),holiday))
    festival_items=[lid(x) for x in fitems]
    holiday_rows=[]
    for name,work in holidays: holiday_rows.extend((lid(name),work))
    # Normalize list offsets to u16 spans after validating ranges.
    if any(off+count>len(a_items) for off,count in day_spans): raise ValueError('almanac list span outside item array')
    day_list_ids=[int(x) for x in dlists]
    if any(x>=len(day_spans) for x in day_list_ids): raise ValueError('bad activity list index')
    dirs=[(sid(row[0]),*[sid(v) for v in row[1:]]) for row in direction_values]

    # Section payloads: each includes a fixed-width sequence; all integers are little-endian.
    sections=[
      (1,1,len(pool),bytes(pool)), (2,4,len(offsets),encode_u32(offsets)),
      (3,2,len(lunar_days),encode_u16(lunar_days)), (4,10,len(details),encode_u16(lunar_details)),
      (5,4,len(fspans),encode_pairs(fspans,'H')), (6,2,len(festival_items),encode_u16(festival_items)),
      (7,4,len(holidays),encode_u16(holiday_rows)), (8,3,73414,bytes(dcycles)),
      (9,8,len(day_spans),encode_pairs(day_spans,'I')), (10,2,len(almanac_items),encode_u16(almanac_items)),
      (11,4,73414,encode_u16(day_list_ids)), (12,2,len(dirs),encode_u16([x[0] for x in dirs])),
      (13,8,len(dirs),encode_u16([v for x in dirs for v in x[1:]])),
      (14,2,len(years),encode_u16([aid(x) for x in years])),
      (15,2,len(cycles),encode_u16([aid(x) for x in cycles])),
    ]
    # Spans in sections 5 and 9 contain pairs, so element_size denotes the whole row.
    head=bytearray(MAGIC+struct.pack('<HHI',VERSION,len(sections),73414))
    for sid_,width,count,payload in sections:
        head.extend(struct.pack('<HHII',sid_,width,count,len(payload)))
    for _,_,_,payload in sections: head.extend(payload)
    blob=bytes(head)
    output=a.output.resolve(); manifest_path=a.manifest.resolve(); output.parent.mkdir(parents=True,exist_ok=True); manifest_path.parent.mkdir(parents=True,exist_ok=True)
    output.write_bytes(blob)
    metadata={
      'format':'HARBALM1','formatVersion':VERSION,'sourceProject':'Lume native-rebuild compiled almanac/calendar snapshots',
      'upstreamLibrary':'lunar-javascript 1.7.7','upstreamLicense':'MIT','copyright':'Copyright (c) 2018 6tail',
      'range':{'first':'1900-01-01','last':'2100-12-31','days':73414},
      'sourceHashes':{
        'almanac_data.inc':sha(af),'almanac_data.sources.json':sha((aldir/'almanac_data.sources.json').read_bytes()),
        'almanac_directions.inc':sha(df),'almanac_directions.sources.json':sha((aldir/'almanac_directions.sources.json').read_bytes()),
        'lunar_data.inc':sha(lf),'lunar_data.sources.json':sha((caldir/'lunar_data.sources.json').read_bytes()),
        'upstreamInputs':lm['sourceFiles']},
      'sourceManifestClaims':{'almanac':am,'lunar':lm,'directions':dm},
      'counts':{'mergedStrings':len(strings),'lunarDetails':len(details),'festivalLists':len(fspans),'holidays':len(holidays),
        'almanacLists':len(day_spans),'activityItems':len(almanac_items),'directionStems':len(dirs)},
      'encoding':'little-endian section directory, UTF-8 NUL string pool, deduplicated daily detail indices and compact fixed-width references',
      'bytes':len(blob),'sha256':sha(blob),'generator':'tools/generate.py; deterministic; no network or timestamps',
      'holidayPolicy':'Only published holiday schedules in the source snapshot are returned; otherwise None.',
    }
    manifest_path.write_text(json.dumps(metadata,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
    print(json.dumps({'days':73414,'bytes':len(blob),'sha256':sha(blob),'manifest':str(manifest_path)},ensure_ascii=False))

if __name__=='__main__': main()
