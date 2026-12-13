"""Seal one exact real batch, three archives, receipts and generic publication pins."""
from __future__ import annotations
import argparse
import os
from pathlib import Path
import shutil
import zipfile
from config import *
from package import members,write_zip

def pin(path,**extras):return dict(binding(path),**extras)

def release_row(path,source,base=None):
    relative_path(path);source=Path(source)
    return dict(path=path,origin=str(source.resolve()),source=str(source.resolve()),sha256=sha(source),
                bytes=source.stat().st_size,base_sha256=base)

def validate_sessions(sessions):
    need(len(sessions)==28 and all(clean(s) for s in sessions),'all_28_owned_sessions_must_be_clean')
    processes=[p for s in sessions for p in s['processes']]
    need(processes and all(p['natural_exit'] and p.get('exit_matched',p['exit_code']==0) for p in processes),
         'all_registered_processes_must_exit_naturally_as_expected')
    return processes

def main(batch):
    batch=Path(batch).resolve(strict=True);value=require_release(batch);check_frozen(batch)
    globals().update(apply_binding(value['product_context']))
    out=owned_output(batch/'seal');out.mkdir();exports=out/'exports';exports.mkdir()
    public=exports/'tools/preview50/receipts';public.mkdir(parents=True)
    pair=read(batch/'p/public-receipt.json');pr=read(batch/'p/receipt.json')
    package=read(batch/'k/extracted/verified.json');gui=read(batch/'g/verified.json')
    source=read(batch/'s/verified.json');contracts=read(batch/'contracts/verified.json')
    need(all(v['passed'] for v in (pair,pr,package,gui,source,contracts)),'required_stage_has_not_passed')
    need(pair['sequence']==[49,50,49,50] and pair['completed_roundtrips']==5
         and pair['total_processes']==pair['natural_exit0']==62
         and pair['raw_receipt_sha256']==sha(batch/'p/receipt.json'),'five_pair_roundtrips_incomplete')
    need([c['name'] for c in pr['scenarios']]==['empty','persisted','legacy','future','corrupt'],'exact_scenario_set_required')
    for case in pr['scenarios']:
        need([v['version'] for v in case['visits']]==[49,50,49,50],'pair_sequence_changed')
        need(all(sha(p)==h for p,h in case['protected_sha256'].items()),'pair_protected_bytes_changed')
        for visit in case['visits']:
            app=visit['controls_and_lifecycle']['application_settings']
            need(app['same_process'] and app['escape_closed'] and app['production_save_invocations']==0
                 and app['real_Run_write_commands']==0 and visit['calendar_parent_survived']
                 and visit['actual_calendar_menu']['actual_popup'],'pair_original_assertions_incomplete')
    need(package['members']==TRIAL_MEMBERS and [h['host'] for h in package['hosts']]==[
         'WindowsPowerShell51','PowerShell7'],'two_hosts_and_exact_members_required')
    expected_tamper=4*(2*(3+len(CHECKS)+len(OPEN_MODES))+len(COMMANDS))
    for host in package['hosts']:
        need(host['passed'] and len(host['checks'])==28 and len(host['cmd_checks'])==16
             and len(host['tamper_rejections'])==expected_tamper,'complete_host_matrix_required')
        need({r['member'] for r in host['tamper_rejections']}=={
             '49/HarborDock.exe','50/HarborDock.exe','49/harbor-update-installer.exe','50/harbor-update-installer.exe'},
             'both_native_installers_and_products_must_be_tamper_checked')
        need(host.get('auxiliary_tamper_rejections')==sorted(AUXILIARY_MEMBERS),'all80_paired_auxiliary_assets_must_be_tamper_checked')
    need(len(gui['launches'])==4 and all(r['passed'] and r['system_cmd_and_powershell_lineage'] for r in gui['launches']),
         'four_extracted_GUI_lineages_required')
    need([(r['cmd'],r['version'],r['arguments'][0]) for r in gui['launches']]==list(GUI_SPECS),'exact_gui_routes_required')
    need(source['files']==SOURCE_FILES and source['tree']==SOURCE_TREE and source['cargo_executed'] is False
         and contracts['tests']==20 and contracts['failures']==contracts['errors']==0,'source_only_or_pure_contracts_incomplete')
    sessions=[pr['identity'],*[v['native'] for c in pr['scenarios'] for v in c['visits']],
              *[h['native'] for h in package['hosts']],*[g['native'] for g in gui['launches']],source['native']]
    processes=validate_sessions(sessions)
    downloads=batch/'d';expected=members(PRODUCT,ROLLBACK/'HarborDock.exe')
    with zipfile.ZipFile(downloads/TRIAL_NAME) as z:
        need(z.testzip() is None and len(z.infolist())==len(expected)
             and {n:z.read(n) for n in z.namelist()}==expected,'trial_exact_final_byte_readback_failed')
    need(sha(downloads/TRIAL_NAME)==package['zip_sha256']==gui['zip_sha256'],'trial_receipt_identity_changed')
    with zipfile.ZipFile(downloads/SOURCE_NAME) as z:
        need(z.testzip() is None and len(z.infolist())==SOURCE_FILES
             and {n.removeprefix('HarborDesk/'):digest(z.read(n)) for n in z.namelist()}==inventory(PRODUCT/'source'),
             'source_exact_final_byte_readback_failed')
    need(sha(downloads/SOURCE_NAME)==source['zip_sha256']
         and sha(downloads/'rebuild_source.py')==source['rebuild_sha256'],'standalone_source_binding_changed')
    receipts={
        'manifest.json':Path(POLICY['prepared'])/'manifest.json',
        'prepared-input.json':Path(POLICY['prepared'])/'prepared.json',
        'product.json':PRODUCT/'verified.json','product-source.json':PRODUCT/'source.json',
        'rollback-product.json':ROLLBACK/'verified.json','rollback-source.json':ROLLBACK/'source.json',
        'calendar-native.json':PRODUCT/'calendar48-native/calendar48-native-verified.json',
        'update49-native.json':PRODUCT/'update46-native/update46-product-verified.json',
        'update48-native.json':ROLLBACK/'update46-native/update46-product-verified.json',
        'media49-native.json':PRODUCT/'media47-native/media47-cumulative-native.json',
        'media48-native.json':ROLLBACK/'media47-native/media47-cumulative-native.json',
        'pair.json':batch/'p/public-receipt.json','pair-raw.json':batch/'p/receipt.json',
        'package.json':batch/'k/extracted/verified.json','gui.json':batch/'g/verified.json',
        'source-only.json':batch/'s/verified.json','contracts.json':batch/'contracts/verified.json',
        'desktop49-native.json':PRODUCT/'desktop49-native/desktop49-current-verified.json',
        'auxiliary50.json':Path(POLICY['auxiliary_manifest']),'integration49.json':PRODUCT/'integration.json',
        'input.json':batch/'input.json','explicit-release.json':batch/'explicit-release.json','stages.json':batch/'stages.json'}
    for name,path in receipts.items():shutil.copyfile(path,public/name)
    for tag,root in (('frozen',PRODUCT),('rollback',ROLLBACK)):
        rows=inventory(root/'source')
        write_json(public/(tag+'-source-files.json'),dict(schema=1,files=len(rows),tree=tree_digest(rows),
            rows=[dict(path=n,sha256=h,bytes=(root/'source'/n).stat().st_size) for n,h in sorted(rows.items())]))
    write_json(public/'trial-files.json',dict(schema=1,files=len(expected),rows=[
        dict(path=n,sha256=digest(b),bytes=len(b)) for n,b in sorted(expected.items())]))
    baseline=read(OWNED_ROOT/'baseline.json')
    write_json(public/'qualification-conditions.json',dict(schema=1,release_qualification=False,
        pending_qualifications=value['product_context']['pending_qualifications'],
        functional_parity_remaining=value['product_context']['functional_parity_remaining'],
        pending_ledgers=POLICY['pending_ledgers'],
        ordinary_long_profile_clock_WM_CLOSE='current50 original202 profile/WM_CLOSE10s passed; old49 uses qualified extended spelling',
        clock_profile='current50 ordinary absolute; old49 original extended spelling retained',
        settings_profile='ordinary absolute path, original preferences validation',
        public_https_and_host_reminder='pending original environment',
        clean_windows_install_uninstall='pending physical system',
        source_rebuild='source-only executed here; Cargo reconstruction deferred to mainline download verification'))
    raw_paths={Path(r['path']) for r in value['product_context']['raw_evidence']}
    raw_paths.update(Path(r['path']) for r in value['provenance'])
    raw_paths.update((batch/'input.json',batch/'explicit-release.json',batch/'stages.json'))
    for name in ('p','k','g','a','s','contracts'):
        for path in (batch/name).rglob('*'):
            if path.is_file() and 'unpacked' not in path.relative_to(batch/name).parts:raw_paths.add(path)
    raw_paths.update(p for p in batch.iterdir() if p.is_file())
    raw_paths.update((PRODUCT/'HarborDock.exe',PRODUCT/'harbor-update-installer.exe',
                      ROLLBACK/'HarborDock.exe',ROLLBACK/'harbor-update-installer.exe'))
    raw_rows=[pin(p) for p in sorted(raw_paths)]
    write_json(public/'raw-evidence-whitelist.json',dict(schema=1,files=len(raw_rows),rows=raw_rows,
        scope='exact_two_complete_products_and_this_single_batch'))
    failures=[]
    for directory in (OWNED_ROOT,PRODUCT.parent/'product48-1'):
        for name in ('batch-failure.json','failure.local.txt','status.json','failure.json'):
            failures.extend(pin(p) for p in directory.rglob(name) if p.is_file() and not p.is_relative_to(out))
    failures.extend(pin(r['path']) for r in baseline.get('retained_failures',[]))
    write_json(public/'retained-failures.json',dict(schema=1,originals_preserved=True,
        mixed_into_current_pass=False,rows=list({r['path']:r for r in failures}.values())))
    from input_contract import read_product_proof
    current=read_product_proof(PRODUCT)
    summary=dict(schema=1,kind='preview50_49_single_input_paired_delivery',passed=True,
        product_sha256=NEW_SHA,base_sha256=OLD_SHA,source_tree=SOURCE_TREE,source_files=SOURCE_FILES,
        verified_sha256=sha(PRODUCT/'verified.json'),installer_sha256=INSTALLER_SHA,
        rollback_installer_sha256=OLD_INSTALLER_SHA,input_sha256=sha(batch/'input.json'),
        carrier_tree=value['carrier_tree'],jobs_empty=True,forced_cleanup=False,natural_exit=True,
        input_desktop_unchanged=True,frozen_sources_preserved=True,carrier_preserved=True,
        cumulative_input=dict(workspace_passed=current['stages']['workspace']['counts']['passed'],
            workspace_targets=current['stages']['workspace']['targets'],ignored=current['stages']['workspace']['counts']['ignored'],
            doctests_passed=current['stages']['doctests']['counts']['passed'],doctests_targets=current['stages']['doctests']['targets'],
            stages=len(current['stages']),calendar_tests=114,calendar_boards=32,calendar_closes=16,
            calendar_axes=16,calendar_materials=32,calendar_restart=True,rerun=False),
        counts=dict(pair_roundtrips=5,pair_natural_exit0=62,protected_files=pair['protected_files'],
            package_hosts=2,direct_calls_per_host=28,cmd_calls_per_host=16,
            tamper_rejections_per_host=expected_tamper,gui_launches=4,trial_members=TRIAL_MEMBERS,
            auxiliary_assets=len(AUXILIARY_MEMBERS),auxiliary_tamper_rejections_per_host=len(AUXILIARY_MEMBERS),
            source_members=SOURCE_FILES,release_contracts=contracts['tests'],owned_desktop_sessions=len(sessions),
            registered_processes=len(processes),registered_natural_exit0=sum(p['exit_code']==0 for p in processes),
            registered_expected_nonzero=sum(p['exit_code']!=0 for p in processes)),
        receipt_index=[pin(p) for p in receipts.values()],
        receipts={n:pin(p) for n,p in receipts.items()},pending_qualifications=value['product_context']['pending_qualifications'],
        functional_parity_remaining=value['product_context']['functional_parity_remaining'],
        pending_conditions=['P1–P7 and ten real scenes','37 original field conditions','G1 software gates passed; desktop49 real-field and public media platform conditions remain',
            'Real external account/media platform and physical devices','old49 ordinary long-profile boundary retained; current50 original five cases passed',
            'Public HTTPS and host-wide reminders','Clean Windows installation/uninstallation',
            'Downloaded source Cargo reconstruction by mainline'],release_qualification=False,
        cargo_executed=False,worktree_writes=False,git_operations=False,network_operations=False)
    write_json(public/'batch-summary.json',summary)
    tools_files={n:(CARRIER/n).read_bytes() for n in value['carrier_files']}
    tools_files.update({p.relative_to(exports).as_posix():p.read_bytes() for p in exports.rglob('*') if p.is_file()})
    tools_files['rebuild_source.py']=(downloads/'rebuild_source.py').read_bytes()
    write_zip(tools_files,downloads/TOOLS_NAME)
    archives=[dict(role=role,target_path='downloads/'+name,**pin(downloads/name))
              for role,name in (('trial',TRIAL_NAME),('source',SOURCE_NAME),('tools',TOOLS_NAME))]
    releases=[release_row(n,CARRIER/n,value['worktree_base_hashes'][n]) for n in value['carrier_files']]
    releases.extend(release_row(p.relative_to(exports).as_posix(),p) for p in sorted(exports.rglob('*')) if p.is_file())
    releases.extend(release_row(r['target_path'],r['path']) for r in archives)
    need(len(releases)==len({r['path'].casefold() for r in releases}),'exact_release_paths_must_be_unique')
    source_rows=[dict(path=r['path'],source=r['origin'],new_sha256=r['sha256'],bytes=r['bytes'],base_sha256=r['base_sha256'])
                 for r in releases if not r['path'].endswith('.zip')]
    result=dict(summary,carrier=str(CARRIER),qa=str(batch),source_whitelist=source_rows,protected_worktree_inputs=[],
        release_files=releases,download_archives=archives,archive_readback_passed=True,
        tools_files=len(tools_files),source_zip_root='HarborDesk/',rebuild=pin(downloads/'rebuild_source.py',
            member='rebuild_source.py',args=['{source_zip}','{output}'],source_subdir='HarborDesk',timeout_seconds=1800),
        source_only_args=['{source_zip}','{output}','--source-only'],
        publication_compatibility=dict(two_native_installers_required=True,
            current_generic_single_installer_rule='requires explicit C11 50/49 paired installer and80 auxiliary declaration',
            installers={n:digest(expected[n]) for n in ('49/harbor-update-installer.exe','50/harbor-update-installer.exe')}))
    write_json(out/'delivery.json',result)
    releases.append(release_row('tools/preview50/receipts/delivery.json',out/'delivery.json'))
    write_json(out/'release_files.json',dict(schema=1,rows=releases))
    selectors=[pin(batch/'p/receipt.json',selectors=['/identity','/scenarios/*/visits/*/native']),
               pin(batch/'k/extracted/verified.json',selectors=['/hosts/*/native']),
               pin(batch/'g/verified.json',selectors=['/launches/*/native']),
               pin(batch/'s/verified.json',selectors=['/native'])]
    write_json(out/'raw-sessions.json',dict(schema=1,delivery_sessions=selectors,expected_sessions=len(sessions),
                                          expected_registered_processes=len(processes)))
    reserved={'manifest.json','product.json','product-source.json','rollback-product.json','rollback-source.json','delivery.json'}
    request=dict(version=50,product_root=str(PRODUCT),base_root=str(ROLLBACK),manifest=str(Path(POLICY['prepared'])/'manifest.json'),
        delivery=str(out/'delivery.json'),delivery_claims={k:'/'+k for k in ('product_sha256','base_sha256','source_tree',
            'source_files','verified_sha256','pending_qualifications','jobs_empty','forced_cleanup','natural_exit')},
        delivery_sessions=selectors,archive_claims={role:'/download_archives/'+str(i)+'/sha256' for i,role in enumerate(('trial','source','tools'))},
        archives=[dict(role=a['role'],path=a['path'],repository_path=a['target_path'],
                       source_prefix='HarborDesk/' if a['role']=='source' else '') for a in archives],
        release_files=[dict(path=r['path'],origin=r['origin']) for r in releases
            if not r['path'].endswith('.zip') and not (r['path'].startswith('tools/preview50/receipts/') and Path(r['path']).name in reserved)],
        receipt_paths=dict(manifest='tools/preview50/receipts/manifest.json',verified='tools/preview50/receipts/product.json',
            source='tools/preview50/receipts/product-source.json',base_verified='tools/preview50/receipts/rollback-product.json',
            base_source='tools/preview50/receipts/rollback-source.json',delivery='tools/preview50/receipts/delivery.json'),
        extra_input_tools=[],support_source_paths=[],rebuild=result['rebuild'])
    block=out/'readme49-block.md'
    with block.open('x',encoding='utf8',newline='\n') as stream:
        stream.write('<!-- cumulative-release -->\nHarborDock 当前累计版本：0.6.0-preview.50，保留 .49 回退。\n\n'+
            '\n'.join('- ['+Path(a['path']).name+']('+a['target_path']+')' for a in archives)+'\n<!-- /cumulative-release -->\n')
    request['readme_block']=str(block)
    write_json(out/'publication-request-fields.json',dict(request=request,
        mainline_fields_required=['expected_head','artifact_evidence'],
        receipt_mapping_note='delivery target is full seal/delivery.json; tools ZIP batch-summary.json pins the same sessions; delivery itself is published outside its own archive to avoid a self hash cycle',
        all_release_files=str(out/'release_files.json')))
    check_frozen(batch)
    for r in releases:need(sha(r['origin'])==r['sha256'],'final_release_file_changed')
    write_json(out/'worker-verified.json',dict(schema=1,passed=True,delivery=pin(out/'delivery.json'),
        release_files=pin(out/'release_files.json'),raw_sessions=pin(out/'raw-sessions.json'),
        archives=archives,carrier_preserved=True,product_sources_preserved=True,cargo_executed=False,
        release_qualification=False))
    print(json.dumps(dict(passed=True,delivery=str(out/'delivery.json'),release_files=len(releases),
        archives=archives,counts=summary['counts']),ensure_ascii=False),flush=True)
    return result

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('batch',type=Path);main(p.parse_args().batch)
