"""Make a local .34/.33 trial only after the same executable passed each required check."""
import argparse
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0,str(HERE.parent/'taskbar34'))
import trial

VERSION = '0.6.0-preview.34'
need = trial.r.need
read = lambda p: json.loads(p.read_bytes())
NOTES = '''HarborDock · 累计 .34 / .33 本机试用（Windows x64）

1. 解压整个目录。双击 Start-34.cmd，打开「面板 → 任务栏」。Taskbar-34.cmd 可以直达任务栏面板。
2. 这些启动器使用解压目录里的 profile。任务栏面板为只读，不会向 Windows 写入自动隐藏设置。
3. 关闭面板和 Dock，双击 Rollback-33.cmd；再用 Start-34.cmd 可用同一份试用配置返回新版。
4. Check-34.cmd 检查新版的隔离任务栏事务。SHA256SUMS 列出各文件的校验值；evidence.json 记录这对程序的验收。

累计 .34 已并入临时自动隐藏和音乐退出修复。真实任务栏写入及 Explorer 重启的验收留给专用 Windows 账户。公开日常候选仍为 .25。
'''


def evidence(cur, old, pair, music, context, new_sha, old_sha):
    pins = read(HERE/'source-pins.json')
    need(cur['exe_sha256'] == new_sha and cur['version'] == VERSION and [cur['files'],cur['tree']] == pins['output']
         and cur['component_tests'] == pins['tests'] and cur['isolated_self_check'] is True, 'wrong cumulative build')
    need(old['exe_sha256'] == old_sha and old['source_tree'] == trial.r.prev.PUBLIC_NEW[1]
         and old['version'] == 'HarborDesk Dock '+trial.V33, 'wrong adjacent build')
    need(pair['passed'] is True and not pair['contract_failures'] and pair['binary_unchanged'] is True
         and pair['expected_new'] == 'HarborDesk Dock '+VERSION and pair['expected_old'] == old['version']
         and pair['expected_old_sha256'] == pair['old_sha256'] == old_sha
         and pair['expected_new_sha256'] == pair['new_sha256'] == new_sha, 'native receipt does not bind this pair')
    need(pair['top_level'] == {'total':4,'passed':4,'failed':0} and pair['sequence'] == [33,34,33,34]
         and pair['completed_roundtrips'] == 3 and pair['configuration']['protected_seed_files'] == 16
         and pair['menus']['taskbar176_real_panels'] == 12 and pair['menus']['menu175_matches_original33']
         and pair['lifecycle']['natural_exit0'] == pair['lifecycle']['total_processes'] == 41
         and pair['lifecycle']['forced_cleanup_sessions'] == pair['system_mutation_buttons_invoked'] == 0,
         'native rollback did not qualify')
    cases = ['hidden-r1','hidden-r2','visible-r1']
    need(music['exe_sha256'] == music['exe_sha256_after'] == new_sha and music['result'] == 'PASS'
         and music['same_exe_all_rounds'] is True and music['executable_read_handle_closed'] is True
         and music['hidden_timeout_seconds'] == 25 and [row['case'] for row in music['rounds']] == cases
         and all(row['exe_sha256'] == new_sha and row['result'] == 'PASS' and row['worker_exit_code'] == 0
                 for row in music['rounds']), 'music rounds did not qualify this build')
    routes = {r['case']:r['route'] for r in context['cases']}
    need(context['exe_sha256'] == new_sha and context['scope'] == 'read_only_context_command'
         and context['private_job_empty'] and context['input_desktop_unchanged'] and len(context['cases']) == 7
         and routes == {'active_desktop_normal_profile':'interactive-profile','explicit_read_only':'read-only-requested',
                        'private_desktop_isolated_profile':'read-only-desktop','private_desktop_normal_profile_names':'read-only-desktop',
                        **{'active_desktop_redirected_'+k:'read-only-profile' for k in ('APPDATA','LOCALAPPDATA','USERPROFILE')}},
         'context receipt did not qualify')
    return dict(version=VERSION, current_sha256=new_sha, previous_sha256=old_sha, source_tree=cur['tree'],
                component_tests=cur['component_tests'], native_roundtrips=3, natural_exit0=41, protected_files=16,
                music_rounds=cases, checked_contexts=len(routes), system_taskbar_write='not_tested',
                release_qualification=False)


def package(current,old,native,music,context,new_zip,new_check):
    a = (current/'HarborDock.exe').read_bytes(); b = (old/'HarborDock.exe').read_bytes()
    new_sha,old_sha = map(trial.sha,(a,b))
    proof = evidence(read(current/'build.json'), read(old/'verified.json'), read(native), read(music), read(context), new_sha, old_sha)
    members = trial.members(a,b,new_sha,old_sha,NOTES,VERSION,proof)
    trial.write_zip(members,new_zip)
    trial.verify(new_zip,members,new_check,VERSION)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    for arg in ('current','old','native','music','context','new_zip','new_check'): p.add_argument(arg,type=Path)
    package(**vars(p.parse_args()))
