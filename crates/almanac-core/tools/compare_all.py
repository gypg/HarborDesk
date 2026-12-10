from __future__ import annotations
import argparse, datetime, hashlib, json, re, subprocess, tempfile
from pathlib import Path


def sha(b): return hashlib.sha256(b).hexdigest()
def body(t,n):
 m=re.search(r'\b'+re.escape(n)+r'\s*\[\]\s*=\s*(.*?);',t,re.S)
 if not m: raise ValueError(f'missing {n}')
 return m.group(1)
def nums(t,n): return [int(x) for x in re.findall(r'(?<![A-Za-z_])\d+',body(t,n))]
def rows(t,n,size):
 out=[]
 for m in re.finditer(r'\{([^{}]+)\}',body(t,n)):
  x=tuple(map(int,re.findall(r'\d+',m.group(1))))
  if len(x)==size: out.append(x)
 return out
def pool(t,n):
 result=bytearray()
 for s in re.findall(r'"((?:\\.|[^"\\])*)"',body(t,n)):
  i=0
  while i<len(s):
   if s[i]!='\\': result.extend(s[i].encode()); i+=1; continue
   i+=1; j=i
   while j<len(s) and j<i+3 and s[j] in '01234567': j+=1
   if j==i: raise ValueError('unsupported C escape in source pool')
   result.append(int(s[i:j],8)); i=j
 return bytes(result)
def text(pool_bytes, offsets, index):
 start=offsets[index]; end=pool_bytes.index(0,start)
 return pool_bytes[start:end].decode('utf-8')
def strings(t,pool_name,offset_name):
 b=pool(t,pool_name); offs=nums(t,offset_name)
 return [text(b,offs,i) for i in range(len(offs))]
def source_reference(root):
 a=(root/'core/almanac/almanac_data.inc').read_text(encoding='utf-8')
 l=(root/'core/calendar/lunar_data.inc').read_text(encoding='utf-8')
 d=(root/'core/almanac/almanac_directions.inc').read_text(encoding='utf-8')
 astr=strings(a,'kStrings','kOffsets'); lstr=strings(l,'kStringPool','kStringOffsets')
 years=nums(a,'kYears'); cycles=nums(a,'kCycles'); aitems=nums(a,'kItems')
 spans=rows(a,'kLists',2); daycycles=nums(a,'kDayCycles'); daylists=nums(a,'kDayLists')
 days=nums(l,'kDays'); details=rows(l,'kDetails',5); fspans=rows(l,'kFestivalLists',2); fitems=nums(l,'kFestivalItems'); holidays=rows(l,'kHolidays',2)
 dr=[]
 for m in re.finditer(r'\{u8"([^"\\]*)",\{([^{}]+)\}\}',d):
  vals=re.findall(r'u8"([^"\\]*)"',m.group(2)); dr.append((m.group(1),*vals))
 dirmap={x[0]:x[1:] for x in dr}
 out=[]
 start=datetime.date(1900,1,1)
 for i in range(73414):
  date=start+datetime.timedelta(days=i)
  packed=details[days[i]]
  label,lunar,fid,term,hid=packed
  fo,fc=fspans[fid]
  festival=[lstr[fitems[k]] for k in range(fo,fo+fc)]
  holiday=None
  if hid:
   name,work=holidays[hid]; holiday={'name':lstr[name],'work':bool(work)}
  y,m,day=daycycles[i*3:i*3+3]
  ganzhi_day=astr[cycles[day]]
  li,ji=daylists[i*2:i*2+2]
  yo,yc=spans[li]; jo,jc=spans[ji]
  yi=[astr[aitems[k]] for k in range(yo,yo+yc)]
  ji_values=[astr[aitems[k]] for k in range(jo,jo+jc)]
  stem=ganzhi_day[0]
  wealth,joy,fortune,yang=dirmap[stem]
  out.append({'date':date.isoformat(),'label':lstr[label],'lunarDate':lstr[lunar],'festivals':festival,
   'solarTerm':lstr[term] or None,'holiday':holiday,'ganzhiYear':astr[years[y]],
   'ganzhiMonth':astr[cycles[m]],'ganzhiDay':ganzhi_day,'weekday':(date.weekday()+1)%7,
   'yi':yi,'ji':ji_values,'directions':{'wealth':wealth,'joy':joy,'fortune':fortune,'yangNoble':yang}})
 return out

def main():
 ap=argparse.ArgumentParser(description='Independent daily oracle comparison against original Lume native snapshots')
 ap.add_argument('--source-root',required=True,type=Path)
 ap.add_argument('--report',type=Path,default=Path(__file__).resolve().parents[1]/'data/verification.json')
 a=ap.parse_args(); crate=Path(__file__).resolve().parents[1]; root=a.source_root.resolve()
 with tempfile.TemporaryDirectory(prefix='almanac-core-') as tmp:
  export=Path(tmp)/'rust.jsonl'
  cmd=['cargo','run','--offline','--quiet','--manifest-path',str(crate/'Cargo.toml'),'--bin','almanac-dump','--',str(export)]
  run=subprocess.run(cmd,cwd=crate,check=False,capture_output=True,text=True)
  if run.returncode: raise SystemExit(run.stderr or f'cargo returned {run.returncode}')
  actual_bytes=export.read_bytes(); lines=actual_bytes.decode('utf-8').splitlines()
  if len(lines)!=73414: raise AssertionError(f'Rust API exported {len(lines)} lines, expected 73414')
  actual=[json.loads(line) for line in lines]
  expected=source_reference(root)
  differences=[]
  for i,(got,want) in enumerate(zip(actual,expected)):
   if got!=want:
    differences.append({'index':i,'date':want['date'],'expected':want,'actual':got})
    if len(differences)>=10: break
  if differences: raise AssertionError(json.dumps({'differences':differences},ensure_ascii=False,indent=2))
  input_hashes={}
  for p in [root/'core/almanac/almanac_data.inc',root/'core/almanac/almanac_directions.inc',root/'core/calendar/lunar_data.inc']:
   input_hashes[p.name]=sha(p.read_bytes())
  table=crate/'data/almanac.bin'; table_bytes=table.read_bytes()
  report={'passed':True,'independentReference':'Python decoder of original Lume immutable native table arrays; independent of generator and Rust decoder',
   'daysCompared':len(actual),'fieldComparisons':len(actual)*13,'differences':0,
   'firstDate':actual[0]['date'],'lastDate':actual[-1]['date'],
   'exportJsonlBytes':len(actual_bytes),'exportJsonlSha256':sha(actual_bytes),
   'tableBytes':len(table_bytes),'tableSha256':sha(table_bytes),'sourceInputsSha256':input_hashes,
   'rustCheck':run.stderr.strip()}
  out=a.report.resolve(); out.parent.mkdir(parents=True,exist_ok=True); out.write_text(json.dumps(report,ensure_ascii=False,indent=2)+'\n',encoding='utf-8')
  print(json.dumps(report,ensure_ascii=False))
if __name__=='__main__':main()
