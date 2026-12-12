"""Verify private check outputs and emit a path-free receipt, one independently built pair per row."""
import argparse
import json
from pathlib import Path

import replay33 as r

def load(p):return json.loads(p.read_bytes())


def one(root):
    s=load(root/'source.json'); first=not (root/'verified.json').is_file()
    if first:
        native=root/'native-after-receipt-fix';wal=root/'recovery-after-receipt-fix';old_hash=r.BASE_EXE
    else:
        native=root/'native';wal=root/'recovery';old_hash=load(root/'verified.json')['paired_sha256']
    n=load(native/'result.json'); w=load(wal/'result.json')
    exe=root/'HarborDock.exe'; probe=root/'match-monitor.exe'
    r.need(n['developer_sha256']==r.archive.digest(exe) and n['previous_sha256']==old_hash and
           n['probe_sha256']==r.archive.digest(probe) and n['screenshot_sha256']==r.archive.digest(native/'fresh-panel.png'), 'pair differs')
    fresh_old=root/'previous-HarborDock.exe'
    r.need(old_hash==(r.archive.digest(fresh_old) if fresh_old.exists() else r.BASE_EXE),'previous binary differs')
    b=(s['base_files'],s['base_digest']);t=(s['files'],s['digest'])
    r.need(b in r.SOURCES and r.SOURCES[b]==(s['base_source_zip_sha256'],t) and r.inventory(root/'source')==t,'source differs')
    r.need(len(n['checks'])==len(set(n['checks']))==26 and n['normal_dock_panel_pairs']==6 and n['system_setter_requested'] is False
           and n['physical_mixed_dpi']==n['physical_wallpaper_apply_restore']=='not_tested','incomplete window checks')
    r.need(len(w['sequence'])==11 and w['native_shell_writes']==0 and all(w[k] is True for k in
         ('future_record_identity_preserved','global_placement_preserved','selected_target_conflict_preserved_by_both','untargeted_manual_edit_preserved')),'incomplete recovery')
    r.need((root/'hidden.log').read_text(encoding='utf8').splitlines()==
           ['PASS isolated static wallpaper preview and restore with native controls and an injected backend'],'hidden controls failed')
    tests=r.component_count((root/'wallpaper-tests.log').read_text(encoding='utf8',errors='replace'))
    if not first:
        proof=load(root/'verified.json')
        r.need(proof['native']==n and proof['recovery']==w and proof['component_tests']==tests and proof['exe_sha256']==n['developer_sha256']
               and proof['source_tree']==s['digest'] and proof['version']==r.VERSION+'33','aggregate receipt differs')
    return dict(previous_origin='fresh_adjacent_build' if fresh_old.exists() else 'sealed_binary',exe_sha256=n['developer_sha256'],
                adjacent_exe_sha256=old_hash,probe_sha256=n['probe_sha256'],source_files=s['files'],source_tree_sha256=s['digest'],
                first_driver_outcome='stopped_after_success_line_due_to_trailing_newline' if first else 'passed',
                component_tests=tests,native_checks=len(n['checks']),normal_dock_panel_pairs=n['normal_dock_panel_pairs'],
                independent_recovery_processes=len(w['sequence']),physical_wallpaper_writes=0,
                native_receipt_sha256=r.archive.digest(native/'result.json'),recovery_receipt_sha256=r.archive.digest(wal/'result.json'),
                component_log_sha256=r.archive.digest(root/'wallpaper-tests.log'),screenshot_sha256=n['screenshot_sha256'])


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('roots',nargs='+',type=Path);p.add_argument('--out',type=Path,required=True)
    a=p.parse_args(); rows=[one(root) for root in a.roots]
    r.need(len(set(x['exe_sha256'] for x in rows))==len(rows),'duplicate build')
    r.archive.json_new(a.out,dict(scope='development_windows10_single_display',release_qualification=False,
                               runs=rows,physical_wallpaper_apply_restore='not_tested',explorer_restart='not_tested',physical_mixed_dpi='not_tested'))
