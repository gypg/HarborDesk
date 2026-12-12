"""Validate all 13 actual native settings cases in the cumulative Rust product."""
import argparse,hashlib,json,os,subprocess,time
from pathlib import Path
PASS='PASS settings43: 13 native cases, language/theme/scale consumers, own HKCU cleanup and natural product exit'
PRODUCT_TEXT='PASS hidden unified settings panel: application preferences, language/theme/scale, explicit startup transactions and grouped saves'
CASES={
'controls_hidden_tab_order','edit_focus_cancel_reload_zero_write','explicit_save_all_fields_and_qa_startup',
'english_dark_scale_actual_consumer','traditional_simplified_and_light_actual_consumer',
'five_scales_and_native_scroll_reachability','invalid_draft_save_failure_reverts_ui',
'qa_disable_and_neighbor_preservation','external_file_guard_and_reload_recovery',
'foreign_startup_preserved_and_failure_visible','original_settings_consume_shared_language_theme_scale',
'escape_cancel_fonts_brush_released','qa_key_cleanup'}
def need(ok,message):
    if not ok:raise AssertionError(message)
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def check_lines(lines):
    need(lines and lines[-1]==PRODUCT_TEXT,'Cumulative product settings summary mismatch')
    rows=[json.loads(line) for line in lines[:-1]]
    cases=[r for r in rows if 'native_case' in r]
    life=[r for r in rows if 'native_case' not in r]
    need(len(cases)==13 and {r['native_case'] for r in cases}==CASES and all(r['status']=='PASS' for r in cases),'13 unique native cases must pass')
    need(len(life)==1 and all(life[0].get(k) is True for k in ['private_desktop_closed','original_thread_desktop_restored','foreground_unchanged','temporary_profile_removed']) and life[0].get('real_run_written') is False,'Native desktop/profile cleanup mismatch')
    cleanup=next(r for r in cases if r['native_case']=='qa_key_cleanup')
    need(cleanup.get('temporary_hkcu') is True and cleanup.get('neighbor_preserved') is True and cleanup.get('real_run_written') is False and cleanup['key'].startswith('Software\\HarborDesk.Settings43QA-'),'Owned HKCU cleanup/neighbor preservation mismatch')
    return cases,life[0]
def main(exe):
    source=Path(__file__).resolve().parents[2]
    stage=Path(os.environ['HARBOR_BATCH_STAGE_DIRECTORY'])
    need(stage.is_absolute() and stage.is_dir() and not stage.resolve().is_relative_to(source.resolve()),'External existing QA stage required')
    exe=Path(exe).resolve(strict=True);before=sha(exe);started=time.monotonic()
    result=subprocess.run([str(exe),'--settings-check'],cwd=source,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=170,creationflags=0x08000000)
    for name,data in [('settings-product.stdout.log',result.stdout),('settings-product.stderr.log',result.stderr)]:
        with (stage/name).open('xb') as stream:stream.write(data)
    need(result.returncode==0 and sha(exe)==before,'Native settings product failed or bytes changed; logs retained')
    cases,life=check_lines(result.stdout.decode('utf-8').splitlines())
    proof={'schema':1,'passed':True,'kind':'actual_cumulative_settings43_product_native_cases','product_sha256':before,'native_cases':cases,'native_lifecycle':life,
        'exit_code':result.returncode,'elapsed_seconds':round(time.monotonic()-started,3),'stdout_sha256':sha(stage/'settings-product.stdout.log'),'stderr_sha256':sha(stage/'settings-product.stderr.log')}
    with (stage/'settings-product-verified.json').open('x',encoding='utf-8',newline='\n') as stream:json.dump(proof,stream,ensure_ascii=False,indent=2);stream.write('\n')
    print(PASS)
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--exe',type=Path,required=True);main(p.parse_args().exe)
