"""Read-only validation of complete cumulative products and their raw evidence."""
from __future__ import annotations
import argparse
from pathlib import Path
from config import (POLICY, PRODUCT, ROLLBACK, binding, digest, inventory, need,
                    read, relative_path, sha, tree_digest, write_json)


def validate_summary(value, requirement):
    need(value.get('kind')=='hash_pinned_cumulative_rust_batch' and value.get('passed') is True
         and value.get('source_preserved') is True,'complete_cumulative_product_required')
    for key, expected in (('version',requirement['version']),('base_version',requirement['base_version']),
        ('files',requirement['source_files']),('tree',requirement['source_tree']),
        ('manifest_sha256',requirement['manifest_sha256'])):
        need(value.get(key)==expected,'product_summary_mismatch:'+key)
    need(set(value.get('stages',{}))==set(requirement['stages']),'exact_cumulative_stage_set_required')
    for label,expected in (('workspace',requirement['workspace']),('doctests',requirement['doctests'])):
        stage=value['stages'][label]
        need(stage.get('passed') is True and stage.get('targets')==expected['targets']
             and stage.get('counts',{}).get('passed')==expected['passed']
             and stage['counts'].get('ignored')==expected['ignored']
             and stage['counts'].get('failed')==0,'cumulative_counts_mismatch:'+label)
    need(value.get('release_qualification') is False,'qualification_ledger_must_remain_explicit')


def validate_execution(row):
    need(row.get('exit_code')==0 and row.get('natural_exit') is True
         and row.get('assigned_before_resume') is True and row.get('registered') is True
         and row.get('desktop')=='owned_never_activated'
         and row.get('input_desktop_never_activated') is True
         and row.get('input_desktop_unchanged') is True
         and row.get('job_empty_before_close') is True and row.get('job_empty_after_cleanup') is True
         and row.get('remaining_owned_processes')==0 and row.get('desktop_handle_closed') is True
         and row.get('timed_out') is False and not row.get('cleanup_errors')
         and row.get('test_command_passed') is True and row.get('isolation_checks_passed') is True,
         'cumulative_stage_execution_incomplete')


def validate_stage(root, summary, name, row):
    relative_path(row['receipt'])
    path=root/row['receipt']
    need(path.resolve().is_relative_to(root.resolve()) and sha(path)==row['receipt_sha256'],
         'stage_receipt_hash_mismatch:'+name)
    need(row.get('passed') is True and row.get('natural_exit') is True
         and row.get('input_desktop_unchanged') is True,'summary_stage_not_complete:'+name)
    receipt=read(path)
    need(receipt.get('passed') is True and receipt.get('stage')==name
         and receipt.get('version')==summary['version']
         and receipt.get('manifest_sha256')==summary['manifest_sha256']
         and receipt.get('tested_files')==summary['files']
         and receipt.get('tested_tree')==summary['tree'] and receipt.get('tested_tree_preserved') is True,
         'stage_input_identity_mismatch:'+name)
    validate_execution(receipt['execution'])
    logs=[]
    need(receipt.get('logs'),'raw_stage_logs_required:'+name)
    for log,expected in receipt['logs'].items():
        relative_path(log); target=path.parent/log
        need(target.resolve().is_relative_to(path.parent.resolve()) and sha(target)==expected,
             'raw_stage_log_hash_mismatch:'+name+'/'+log)
        logs.append(binding(target))
    if name in ('workspace','doctests','calendar48'):
        audit=receipt.get('audit') or raw_current_audit(root,name,receipt)
        need(audit['top_level_summary']==row['counts']
             and audit['top_level_completed_targets']==audit['cargo_reported_targets']==row['targets']
             and audit['all_reported_targets_completed'] is True
             and not audit['pending_suites'] and not audit['failed_tests'],
             'unfinished_or_mismatched_rust_audit:'+name)
    return dict(receipt=binding(path),logs=logs)


def verify_material_rows(rows, axis):
    expected=({f'theme-{t}-{v}.ppm' for t in range(8) for v in (1,2)} if axis else
              {f'calendar-{t}-material-{m}.ppm' for t in range(8) for m in range(4)})
    need(len(rows)==len(expected) and {r['name'] for r in rows}==expected,'calendar_readback_exact_set_required')
    for r in rows:
        need(r['bytes']>0 and r['width']>=32 and r['height']>=32 and len(r['sha256'])==64,
             'calendar_readback_metadata_invalid')
        if axis: need(r['distinct_colors']>8,'timeline_readback_flat')
        else:
            theme,material=r['name'].removeprefix('calendar-').removesuffix('.ppm').split('-material-')
            need((r['width'],r['height'])==(192,128),'material_readback_dimensions')
            expected_rgb=([0,0,0] if theme=='2' else [44,44,46]) if material=='2' else [1,2,3] if material=='3' else None
            need(r.get('expected_flat_rgb')==expected_rgb,'material_semantic_rgb_mismatch')
            need(r['distinct_colors']==1 if expected_rgb is not None else r['distinct_colors']>8,
                 'material_specific_color_contract')
    if not axis:
        for t in range(8):
            need(len({r['sha256'] for r in rows if r['name'].startswith(f'calendar-{t}-')})==4,
                 'four_material_arrays_must_differ')


def verify_calendar_native(root,proof):
    path=root/'calendar48-native/calendar48-native-verified.json'
    native=read(path)
    need(native.get('passed') is True and native.get('kind')=='actual_cumulative_calendar48_example'
         and native.get('product_sha256')==proof['exe_sha256'],'calendar_native_product_binding')
    for key,expected in (('theme_board_cases',32),('queued_natural_closes',16),('saved_scales',[75,100,125,150,200])):
        need(native.get(key)==expected,'calendar_native_missing:'+key)
    need(proof['stages']['calendar48']['counts']['passed']==114
         and proof['stages']['calendar48']['targets']==4,'calendar_114_actual_tests_required')
    need(len(native['processes'])==4 and len({r['pid'] for r in native['processes']})==4
         and all(r['natural_exit'] is True and r['exit_code']==0 and not r['forced_cleanup']
                 for r in native['processes']),'calendar_native_lifecycle_or_restart_incomplete')
    for rows,sub,axis in ((native['timeline_readbacks'],'axis',True),(native['material_readbacks'],'materials',False)):
        verify_material_rows(rows,axis)
        actual={}
        for row in rows:
            image=root/'calendar48-native/c48'/sub/row['name']
            need(sha(image)==row['sha256'] and image.stat().st_size==row['bytes'],'calendar_pixel_evidence_changed')
            raw=image.read_bytes().split(b'\n',3)
            need(len(raw)==4 and raw[0]==b'P6' and raw[2]==b'255'
                 and raw[1].split()==[str(row['width']).encode(),str(row['height']).encode()]
                 and len(raw[3])==row['width']*row['height']*3,'calendar_pixel_raw_shape')
            colors={raw[3][i:i+3] for i in range(0,len(raw[3]),3)}
            need(len(colors)==row['distinct_colors'],'calendar_distinct_pixel_count')
            if row.get('expected_flat_rgb') is not None:
                need(colors=={bytes(row['expected_flat_rgb'])},'calendar_flat_raw_rgb_mismatch')
            actual[row['name']]=binding(image)
    required={'tasks-v1.json','task-series-v1.json','calendar-schedule-v1.json'}
    need(native['restart_before']==native['restart_after'] and required<=native['restart_after'].keys(),
         'calendar_two_process_restart_bytes_mismatch')
    for name,h in native['restart_after'].items():
        relative_path(name)
        need(sha(root/'calendar48-native/c48/restart'/name)==h,'calendar_restart_raw_changed')
    material=proof['stages']['calendar48-material-contracts']
    need(material['passed'] is True,'calendar_material_contract_stage_missing')
    return binding(path)


def verify_helper(root,proof,old_hash=None):
    native=read(root/'update46-native/update46-product-verified.json')
    helper=root/'harbor-update-installer.exe'
    need(native['passed'] is True and native['exe_sha256']==proof['exe_sha256']
         and native['installer_sha256']==sha(helper)
         and native['fixture_sha256']['harbor-update-installer.exe']==sha(helper),
         'side_by_side_installer_native_hash_mismatch')
    if old_hash: need(native['old_exe_sha256']==old_hash,'update_native_rollback_binding')
    return sha(helper)


def verify_product(root,requirement,pinned_verified=None):
    need((root/'verified.json').is_file(),'complete_verified_product_missing:'+str(root))
    if pinned_verified: need(sha(root/'verified.json')==pinned_verified,'rollback_verified_changed')
    proof=read_product_proof(root);validate_summary(proof,requirement)
    need(sha(root/'HarborDock.exe')==proof['exe_sha256'],'product_exe_hash_mismatch')
    files=inventory(root/'source')
    need(len(files)==proof['files'] and tree_digest(files)==proof['tree'],'product_source_tree_mismatch')
    source=read(root/'source.json')
    need(source['files']==proof['files'] and source['tree']==proof['tree']
         and source['baseline_preserved'] is True and not source['outside_allowed']
         and source['manifest_sha256']==proof['manifest_sha256'],'product_source_proof_mismatch')
    stages={n:validate_stage(root,proof,n,row) for n,row in sorted(proof['stages'].items())}
    return dict(path=str(root),verified=binding(root/'verified.json'),source=binding(root/'source.json'),
                exe_sha256=proof['exe_sha256'],files=proof['files'],tree=proof['tree'],
                manifest_sha256=proof['manifest_sha256'],stages=stages),proof,files


def verify_desktop49(root,proof,files):
    native=read(root/'desktop49-native/desktop49-current-verified.json')
    assets=read(root/'auxiliary50.json')
    need(native['passed'] and native['product_sha256']==proof['exe_sha256']
         and native['source']==str(root/'source') and sorted(r['assertions'] for r in native['binaries'])==[5,11],
         'current49_native_identity_or_assertions')
    required={'policy49-'+str(i) for i in range(1,7)}|{'desktop49-module','desktop49-tools','desktop49-native','desktop49-native-contracts'}
    need(required<=proof['stages'].keys(),'current49_required_stages_missing')
    for i in range(1,7):
        row=proof['stages']['policy49-'+str(i)]
        need(row['counts']['passed']==1 and row['counts']['failed']==0 and row['targets']==1,'current49_six_test_count')
    need(proof['stages']['desktop49-module']['counts']['passed']==137 and proof['stages']['desktop49-module']['targets']==10,'current49_module_counts')
    helpers={r['name']:r['sha256'] for r in native['binaries']}
    need(set(helpers)=={'desktop-icons-manager.exe','desktop49-taskbar.exe'},'current49_native_helpers')
    prefix='crates/taskbar34-live/payload/2026.1/'
    expected={'50/'+n:h for n,h in helpers.items()}
    expected.update({'50/taskbar-core/2026.1/'+n[len(prefix):]:h for n,h in files.items() if n.startswith(prefix)})
    need(assets['passed'] and {r['member']:r['artifact']['sha256'] for r in assets['members']}==expected and len(expected)==40,'current49_auxiliary_exact_set')
    for n,h in expected.items():need(sha(root/n.removeprefix('50/'))==h,'current49_deployed_auxiliary_changed:'+n)
    need(native['actual_explorer_writes']==native['system_ABM_calls']==0,'current49_field_ledger')
    for row in native['binaries']:
        need(sha(row['built'])==sha(row['copied'])==row['sha256'] and row['runner']['exit_code']==0
             and row['runner']['job_active']==0 and not row['runner']['timeout'],'current49_actual_target_or_exit')
    return binding(root/'desktop49-native/desktop49-current-verified.json')


def verify_products(product,rollback,policy=None):
    policy=POLICY if policy is None else policy
    product,rollback=Path(product).resolve(),Path(rollback).resolve()
    need(product==Path(policy['product']).resolve() and rollback==Path(policy['rollback']).resolve(),'exact_G1_50_49_pair_required')
    prepared=Path(policy['prepared'])
    need(sha(prepared/'manifest.json')==policy['prepared_manifest_sha256'],'current50_manifest_changed')
    current,proof,files=verify_product(product,policy['current'])
    old,previous,old_files=verify_product(rollback,policy['rollback_requirements'],policy['rollback_verified_sha256'])
    changed=validate_delta(read(prepared/'manifest.json'),files,old_files)
    need(len(changed)==policy['overlay_paths'] and len(proof['stages'])==60,'exact_three_item_full_input_required')
    current['installer_sha256']=verify_helper(product,proof,old['exe_sha256'])
    old['installer_sha256']=verify_helper(rollback,previous)
    current['calendar_native']=verify_calendar_native(product,proof)
    native=read(product/'desktop49-native/desktop49-current-verified.json')
    need(native['passed'] and native['product_sha256']==proof['exe_sha256'] and native['source']==str(product/'source')
         and sorted(r['assertions'] for r in native['binaries'])==[5,11],'current50_inherited_desktop_native_required')
    for kind,count in [('provider',48),('cache',40),('media47',50),('ui',13),('product-ui',13),('visual',15)]:
        path=product/('music50-'+kind+'-native/music50-current-verified.json');row=read(path)
        need(row['passed'] and row['records']==count and row['product_sha256']==proof['exe_sha256']
             and row['source']==str(product/'source'),'current50_music_gate:'+kind)
    paths=read(product/'group1-path-cases-1/path-boundary-result.json')
    need(paths['passed'] and paths['product_sha256']==proof['exe_sha256'] and len(paths['cases'])==5
         and all(r['passed'] for r in paths['cases']),'current50_original_path_matrix')
    need([r.get('profile_length',r.get('extraction_root_length')) for r in paths['cases']]==[202,202,104,109,96],
         'original_path_boundaries_changed')
    assets=read(Path(policy['auxiliary_manifest']))
    need(assets['passed'] and len(assets['members'])==80,'both_frozen_desktop_deployments_required')
    for row in assets['members']:need(sha(row['artifact']['path'])==row['artifact']['sha256'],'paired_auxiliary_changed')
    for p,v in ((product,proof),(rollback,previous)):
        media=read(p/'media47-native/media47-cumulative-native.json')
        need(media['passed'] and media['owned_loopback_contracts']==45 and media['native_ui_lifecycles']==5
             and media['input_sha256'][str(p/'HarborDock.exe')]==v['exe_sha256'],'paired_media47_identity')
    pending=proof['pending_qualifications']
    need({r['id'] for r in pending}>={r['id'] for r in previous['pending_qualifications']},'pending_qualification_lost')
    raw=[]
    for root,value in ((product,proof),(rollback,previous)):
        paths={root/'verified.json',root/'source.json'}
        for row in value['stages'].values():paths.update(p for p in (root/row['receipt']).parent.rglob('*') if p.is_file())
        raw.extend(binding(p) for p in sorted(paths))
    raw.extend((binding(Path(policy['auxiliary_manifest'])),binding(product/'integration.json')))
    raw.extend(binding(p) for p in sorted((product/'group1-path-cases-1').rglob('*')) if p.is_file())
    return dict(schema=1,kind='preview50_verified_product_pair',current=current,rollback=old,
        exact_product_delta=[dict(path=n,before=a,after=b) for n,(a,b) in sorted(changed.items())],raw_evidence=raw,
        pending_qualifications=pending,functional_parity_remaining=proof['functional_parity_remaining'],release_qualification=False)


def validate_delta(manifest,files,old_files):
    expected={r['path']:(r['before_sha256'],r['after_sha256']) for r in manifest['overlay']}
    changed={name:(old_files.get(name),files.get(name)) for name in old_files.keys()|files.keys()
             if old_files.get(name)!=files.get(name)}
    need(changed==expected and not manifest['allowed_prefixes']
         and len(expected)==len(manifest['overlay'])==len(manifest['allowed_files'])
         and set(changed)==set(manifest['allowed_files']),'exact_source_delta_whitelist_mismatch')
    return changed


def main(out):
    from config import owned_output
    out=owned_output(out);out.mkdir()
    try:
        context=verify_products(PRODUCT,ROLLBACK)
        write_json(out/'verified.json',dict(passed=True,scope='complete_product_proof_readback',context=context))
        return True
    except (ValueError,KeyError,OSError) as error:
        write_json(out/'status.json',dict(passed=False,scope='complete_product_proof_readback',
            error_type=type(error).__name__,error=str(error),products_marked_passed=False))
        return False


if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('out',type=Path)
    raise SystemExit(0 if main(p.parse_args().out) else 1)


def raw_current_audit(root, name, row):
    from support.audit_counts import summarize
    summary = read(root/'verified.json')['stages'][name]
    path = root/summary['receipt']
    need(sha(path)==summary['receipt_sha256'],'original_current_receipt_changed:'+name)
    for leaf in ('stdout.log','stderr.log'):
        need(sha(path.parent/leaf)==row['logs'][leaf],'original_current_log_changed:'+name)
    audit=summarize(path.parent)
    need(audit['top_level_summary']['failed']==0 and audit['all_reported_targets_completed']
         and audit['top_level_completed_targets']==audit['cargo_reported_targets']>0
         and not audit['pending_suites'] and not audit['failed_tests'],'original_current_log_audit_incomplete')
    validate_execution(row['execution'])
    return audit


def read_product_proof(root):
    proof=read(root/'verified.json')
    if root==PRODUCT:
        for name in ('workspace','doctests'):
            summary=proof['stages'][name]
            if 'counts' not in summary or 'targets' not in summary:
                row=read(root/summary['receipt'])
                audit=raw_current_audit(root,name,row)
                summary.update(counts=audit['top_level_summary'],targets=audit['top_level_completed_targets'])
    return proof
