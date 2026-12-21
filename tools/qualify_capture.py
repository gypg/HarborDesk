"""组合真实 .27→.26 的 30 项原生验收：继承 .26 的 29 项，加 capture_panel。

  python -B -X utf8 tools/qualify_capture.py EXE PREVIOUS26 NEW_OUTPUT
      [--previous-proof FROZEN26_MANIFEST]
  python -B -X utf8 tools/qualify_capture.py --check-contracts

默认回退证明为 docs/validation/preview-26.json，并交叉检查可用的便携发行回执。
显式 freeze.json（version/binary_sha256/完整 source_commit）只选择
development_regression；同一绝对路径传给捕获和更新子命令。输入在启动前、
版本探测后、分发前和完成后重验。开发与默认 candidate_regression 都写明
release_qualification:false；native-summary.json 保留编排器原始结果。
--check-contracts 仅检查 Python CLI 和纯版本选择函数，不运行产品。

参考：01 Lume 的 apps/shell/radial_session.cpp 先隐藏径向入口并等输入释放，
screenshot_editor.cpp 的 Start 立即捕获，Stop 释放捕获、窗口、图像和历史；
tests/unit/screenshot_editor_test.cpp 通过 EditorPorts 注入生成图像。
02 GlassBoard 的 GlassCapture.cs 面向壁纸/WorkerW，BoardWindow.cs 的局部
CopyFromScreen 面向背景；没有找到相同的空态标注入口。WidgetManager.Dispose
和 Controller.Quit 停计时器并关闭窗口。独立 capture_panel_smoke 的真实空窗
生命周期与生成图像自检分别负责相应证据，组合不请求系统捕获。

版本证明对照：01 tools/package-folia-runtime.ps1 在归档读回后重验清单散列，
tools/release/bump-version.mjs 严格核对版本；02 pack-release.ps1 校验发布包，
src/GlassBoard/UpdateRules.cs 区分版本、摘要及 Draft/Prerelease。对两份参考的
tools/tests 发布脚本及版本/更新源码检索未找到等价的相邻开发 freeze 验收协议。
"""

from __future__ import annotations

import argparse
import ast
import contextlib
import hashlib
import importlib
import inspect
import io
import json
import os
import re
from pathlib import Path

from qualify_appearance import _read_version, _sha256
from qualify_desktop import suite as desktop_suite
from qualify_updates import REQUIRED as INHERITED_CASES, extra_cases


ROOT = Path(__file__).resolve().parents[1]
PREVIOUS_PROOF = ROOT / 'docs/validation/preview-26.json'
CANDIDATE_VERSION = 'HarborDesk Dock 0.6.0-preview.27'
PREVIOUS_VERSION = 'HarborDesk Dock 0.6.0-preview.26'
REQUIRED = INHERITED_CASES | {'capture_panel'}
REPORT_LIMIT = 8 * 1024 * 1024
SHA256 = re.compile(r'[0-9a-f]{64}')
PAIR_REPORTS = {
    'edge_history': ('exe_version', 'previous_version', CANDIDATE_VERSION, PREVIOUS_VERSION, 'status', 'passed'),
    'appearance': ('exe_version', 'previous_version', CANDIDATE_VERSION, PREVIOUS_VERSION, 'status', 'PASS'),
    'performance_panel': ('candidate_version', 'previous_version', CANDIDATE_VERSION, PREVIOUS_VERSION, 'ok', True),
    'music_lyrics': ('candidate_version', 'previous_version', '0.6.0-preview.27', '0.6.0-preview.26', 'ok', True),
    'update_panel': ('candidate_version', 'previous_version', '0.6.0-preview.27', '0.6.0-preview.26', 'passed', True),
    'capture_panel': ('candidate_version', 'previous_version', CANDIDATE_VERSION, PREVIOUS_VERSION, 'ok', True),
}
ADAPTATIONS = {
    'edge_history': '接受 --candidate-edge-menu .27 --previous-edge-menu .26；两侧保留新指引和 about:blank，严格核对实际 .27/.26。',
    'appearance': '接受 --previous-has-appearance --previous-preview 26；两侧 166/167 及原双向读写/坏文件保护保持。',
    'performance_panel': '接受 --previous-preview 26；两侧 164 开闭，当前版完整采样/停采/恢复保持。',
    'music_lyrics': '保留 --previous-has-lyrics --previous-preview 26 的现有相邻契约。',
    'update_panel': '新增 --previous-preview 26 及 run(..., previous_preview=25)；默认仍 .26/.25，新模式核对 .27/.26 和封存 .26 SHA，两侧 165 开闭。',
    'capture_panel': '保留 EXE --previous PREVIOUS26、确切 .27/.26 版本及实际 .26 SHA 检查。',
}


class CheckFailure(ValueError):
    """Only this tool's path-free validation messages may enter its receipt."""


def require(condition, reason):
    if not condition:
        raise CheckFailure(reason)


def _unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, 'duplicate key or case')
        result[key] = value
    return result


def _read_document(path):
    with Path(path).open('rb') as stream:
        raw = stream.read(REPORT_LIMIT + 1)
    require(len(raw) <= REPORT_LIMIT, 'JSON evidence exceeds size limit')

    def invalid_constant(_value):
        raise ValueError('nonfinite JSON evidence')

    value = json.loads(raw.decode('utf-8'), object_pairs_hook=_unique, parse_constant=invalid_constant)
    require(isinstance(value, dict), 'JSON evidence must be an object')
    return value, hashlib.sha256(raw).hexdigest()


def _read_json(path):
    return _read_document(path)[0]


def validate_versions(candidate, previous):
    require((candidate, previous) == (CANDIDATE_VERSION, PREVIOUS_VERSION),
            'expected exact .27 candidate and adjacent .26 rollback')


def capture_cases(previous, *, previous_proof=None):
    inherited = extra_cases(previous, previous_preview=26)
    require(set(inherited) == {'performance_panel', 'appearance', 'music_lyrics', 'music_transport', 'update_panel'},
            'inherited extra case set changed')
    require(len(INHERITED_CASES) == 29 and 'capture_panel' not in INHERITED_CASES,
            'expected all 29 inherited native cases')
    proof_args = () if previous_proof is None else ('--previous-proof', Path(previous_proof))
    require('--previous-proof' not in inherited['update_panel'], 'inherited update proof must not override selection')
    inherited['update_panel'] += proof_args
    return _unique([*inherited.items(), ('capture_panel', ('capture_panel_smoke.py', '--previous', previous, *proof_args))])


def _parse_contract(module, flags):
    parse = getattr(module, 'parse_args', None)
    if callable(parse):
        parsed = parse(['candidate.exe', '--previous', 'previous.exe', *flags])
        if '--previous-preview' in flags:
            require(getattr(parsed, 'previous_preview', None) == 26, 'CLI changed previous preview')
        if '--previous-proof' in flags:
            require(getattr(parsed, 'previous_proof', None) == Path(flags[flags.index('--previous-proof') + 1]),
                    'CLI did not preserve explicit previous proof')
        return
    # update_panel originally declared argparse only in __main__. Inspect its
    # literal option without executing that block or invoking a product EXE.
    require('--previous-proof' not in flags, 'explicit proof requires a checked argument parser')
    require(module.__name__ == 'update_panel_smoke', 'missing pure argument parser')
    tree = ast.parse(Path(module.__file__).read_text(encoding='utf-8'))
    options = [node for node in ast.walk(tree) if isinstance(node, ast.Call)
               and isinstance(node.func, ast.Attribute) and node.func.attr == 'add_argument'
               and any(isinstance(arg, ast.Constant) and arg.value == '--previous-preview' for arg in node.args)]
    require(len(options) == 1, 'missing explicit previous-preview option')
    for keyword in options[0].keywords:
        if keyword.arg == 'choices':
            require(26 in ast.literal_eval(keyword.value), 'CLI excludes previous preview 26')


def _check_contract(name, module, *, previous_proof=None):
    flags = {
        'edge_history': ['--candidate-edge-menu', '.27', '--previous-edge-menu', '.26'],
        'appearance': ['--previous-has-appearance', '--previous-preview', '26'],
        'performance_panel': ['--previous-preview', '26'],
        'music_lyrics': ['--previous-has-lyrics', '--previous-preview', '26'],
        'update_panel': ['--previous-preview', '26'],
        'capture_panel': [],
    }[name]
    if previous_proof is not None and name in ('capture_panel', 'update_panel'):
        flags += ['--previous-proof', str(previous_proof)]
    _parse_contract(module, flags)
    if name == 'edge_history':
        module.validate_pair('.27', '.26')
        for preview in ('.27', '.26'):
            require(module.menu_contract(preview) == {
                'require_history': True, 'expected_history_title': module.EDGE_MENU_TITLE,
                'expected_closed_title': module.CLOSED_TABS_TITLE,
            } and module.history_target(preview) == 'about:blank', 'unexpected Edge guidance contract')
    elif name == 'appearance':
        module.validate_versions(CANDIDATE_VERSION, PREVIOUS_VERSION,
                                 previous_has_appearance=True, previous_preview=26)
    elif name == 'performance_panel':
        module.validate_versions(CANDIDATE_VERSION, PREVIOUS_VERSION, previous_preview=26)
        require({'previous_menu_164', 'previous_panel_opened', 'previous_closed_process_and_windows'}
                <= module.required_checks(26)
                and 'preview24_menu_164_absent' not in module.required_checks(26),
                'previous performance lifecycle is not required')
    elif name == 'music_lyrics':
        module.validate_versions('0.6.0-preview.27', '0.6.0-preview.26',
                                 previous_has_lyrics=True, previous_preview=26)
    elif name == 'update_panel':
        parameters = inspect.signature(module.run).parameters
        selector = parameters.get('previous_preview')
        require(selector is not None and selector.default == 25, 'missing backward-compatible update selector')
        require('previous_proof' in parameters and parameters['previous_proof'].default is None,
                'update runner cannot receive an explicit proof')
    else:
        module.validate_versions(CANDIDATE_VERSION, PREVIOUS_VERSION)


def contract_status(*, previous_proof=None):
    """读取真实脚本的 CLI/纯函数；结果只表示组合能否选择新契约。"""
    modules = {'edge_history': 'edge_history_ui_smoke', 'appearance': 'dock_appearance_smoke',
               'performance_panel': 'performance_panel_smoke', 'music_lyrics': 'music_lyrics_ui_smoke',
               'update_panel': 'update_panel_smoke', 'capture_panel': 'capture_panel_smoke'}
    checks = {}
    for name, module_name in modules.items():
        try:
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                _check_contract(name, importlib.import_module(module_name), previous_proof=previous_proof)
        except (Exception, SystemExit) as error:
            checks[name] = dict(ready=False, reason=type(error).__name__, required_change=ADAPTATIONS[name])
        else:
            checks[name] = dict(ready=True)
    return dict(ready=all(row['ready'] for row in checks.values()), checks=checks,
                candidate_version=CANDIDATE_VERSION, previous_version=PREVIOUS_VERSION,
                product_executed=False, gui_started=False)


class ContractsPending(ValueError):
    def __init__(self, status):
        super().__init__('inherited scripts do not yet support the exact .27/.26 contract')
        self.status = status


def _validate_result(result, out, candidate_sha, previous_sha, *, previous_evidence=None,
                     previous_proof_sha256=None, development=False):
    require(isinstance(result, dict) and type(result.get('passed')) is bool, 'invalid native result')
    cases = result.get('cases')
    require(isinstance(cases, dict) and set(cases) == REQUIRED, 'expected exactly 29 inherited cases plus capture_panel')
    require(result.get('exe_sha256') == candidate_sha and result.get('previous_sha256') == previous_sha,
            'native result executable hashes differ')
    require(all(isinstance(row, dict) and type(row.get('passed')) is bool for row in cases.values()),
            'invalid native case result')
    require(result['passed'] == all(row['passed'] for row in cases.values()), 'native pass result contradicts cases')
    require(all(not row['passed'] or (type(row.get('exit_code')) is int and row['exit_code'] == 0
                and row.get('normal_exit') is True and row.get('timed_out') is False
                and row.get('stopped') is True) for row in cases.values()),
            'passed case did not exit normally')
    for name, (new_key, old_key, new_version, old_version, passed_key, passed_value) in PAIR_REPORTS.items():
        if not cases[name]['passed']:
            continue
        report = _read_json(out / f'{name}.json')
        require(report.get('exe_sha256') == candidate_sha and report.get('previous_sha256') == previous_sha,
                f'{name}: report executable hashes differ')
        require((report.get(new_key), report.get(old_key)) == (new_version, old_version),
                f'{name}: report is not the actual .27/.26 pair')
        observed = report.get(passed_key)
        require(type(observed) is type(passed_value) and observed == passed_value, f'{name}: report did not pass')
        require(all(key not in report or report[key] is True for key in ('ok', 'passed'))
                and ('status' not in report or report['status'] in ('passed', 'PASS'))
                and ('errors' not in report or report['errors'] == []),
                f'{name}: report has contradictory failure evidence')
        if name in ('appearance', 'performance_panel', 'music_lyrics'):
            require(type(report.get('previous_preview')) is int and report['previous_preview'] == 26,
                    f'{name}: report lacks explicit previous preview 26')
        elif name == 'edge_history':
            require((report.get('candidate_edge_menu_version'), report.get('previous_edge_menu_version')) == ('.27', '.26'),
                    'edge_history: report menu contracts differ')
        if previous_evidence is not None and name == 'capture_panel':
            require(report.get('run_scope') == ('development_regression' if development else 'candidate_regression')
                    and report.get('release_qualification') is False,
                    'capture_panel: report qualification scope differs')
            require(report.get('previous_evidence') == previous_evidence,
                    'capture_panel: report used a different rollback proof')
            require(report.get('previous_evidence_unchanged') is True and report.get('binaries_unchanged') is True,
                    'capture_panel: report lacks unchanged input checks')
        if previous_proof_sha256 is not None and name == 'update_panel':
            evidence = report.get('previous_proof')
            require(isinstance(evidence, dict) and evidence.get('kind') == ('explicit_freeze' if development else 'published')
                    and evidence.get('document_sha256') == previous_proof_sha256
                    and evidence.get('version') == PREVIOUS_VERSION and evidence.get('binary_sha256') == previous_sha,
                    'update_panel: report used a different rollback proof')


def _scope(previous_proof):
    return dict(run_scope='development_regression' if previous_proof is not None else 'candidate_regression',
                release_qualification=False)


def _record_result(out, result):
    """Label the new suite summary, keeping the native dispatcher's bytes intact."""
    if not out.is_dir():
        return
    summary = out / 'summary.json'
    if summary.exists():
        with (out / 'native-summary.json').open('xb') as stream:
            stream.write(summary.read_bytes())
    temporary = out / '.qualified-summary.json.tmp'
    with temporary.open('xb') as stream:
        stream.write((json.dumps(result, ensure_ascii=False, indent=2) + '\n').encode('utf-8'))
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(temporary, summary)


def suite(exe, previous, out, *, previous_proof=None):
    exe, previous, out = Path(exe).resolve(strict=True), Path(previous).resolve(strict=True), Path(out).resolve()
    require(not out.exists(), 'output directory must be new')
    source = Path(PREVIOUS_PROOF if previous_proof is None else previous_proof).resolve(strict=True)
    public, proof_sha = _read_document(source)
    development = previous_proof is not None
    if development:
        require(source.name == 'freeze.json', 'explicit development proof must be freeze.json')
        require(isinstance(public.get('source_commit'), str) and re.fullmatch(r'[0-9a-f]{40}', public['source_commit']),
                'explicit freeze must pin a full source commit')
        previous_proof = source
    require(public.get('version') == PREVIOUS_VERSION and ('released' not in public or public['released'] is True),
            'previous proof must identify .26 and must not be a rejected release attempt')
    expected_sha = public.get('binary_sha256')
    require(isinstance(expected_sha, str) and SHA256.fullmatch(expected_sha), 'invalid .26 proof SHA256')
    candidate_sha, previous_sha = _sha256(exe), _sha256(previous)
    require(previous_sha == expected_sha, 'rollback is not the proved .26 executable')
    require(candidate_sha != previous_sha, 'candidate and rollback must have distinct bytes')
    checkpoints = []

    def unchanged(stage):
        require((_sha256(exe), _sha256(previous)) == (candidate_sha, previous_sha),
                'executable changed during regression')
        require(_read_document(source)[1] == proof_sha, 'previous proof changed during regression')
        checkpoints.append(stage)

    unchanged('before_version_probes')
    validate_versions(_read_version(exe), _read_version(previous))
    unchanged('after_version_probes')
    status = contract_status(previous_proof=previous_proof)
    if not status['ready']:
        raise ContractsPending(status)
    capture = importlib.import_module('capture_panel_smoke')
    update = importlib.import_module('update_panel_smoke')
    rollback = capture.validate_previous_hash(previous_sha, previous_proof=previous_proof, previous=previous)
    update_proof = update.previous_manifest(previous_sha, previous_preview=26, previous_proof=previous_proof)
    checks = rollback.get('checks') if isinstance(rollback, dict) else None
    require(isinstance(rollback, dict) and isinstance(checks, list) and bool(checks) and isinstance(checks[0], dict)
            and rollback.get('category') == ('explicit_freeze_development' if development else 'public_validation')
            and rollback.get('version') == PREVIOUS_VERSION and rollback.get('binary_sha256') == previous_sha
            and checks[0].get('sha256') == proof_sha,
            'capture preflight proof differs from selected proof')
    require(update_proof == dict(kind='explicit_freeze' if development else 'published',
                                version=PREVIOUS_VERSION, binary_sha256=previous_sha, document_sha256=proof_sha),
            'update preflight proof differs from selected proof')
    extra = capture_cases(previous, previous_proof=previous_proof)
    unchanged('before_native_dispatch')
    metadata = dict(**_scope(previous_proof), candidate_version=CANDIDATE_VERSION, previous_version=PREVIOUS_VERSION,
                    inherited_case_count=29, native_case_count=30, previous_evidence=rollback,
                    previous_proof_sha256=proof_sha, input_checkpoints=checkpoints)
    result = None
    try:
        result = desktop_suite(exe, previous, out, previous_has_desktop=True,
                               candidate_edge_menu='.27', previous_edge_menu='.26', additional=extra)
        unchanged('after_native_dispatch')
        require(capture.validate_previous_hash(previous_sha, previous_proof=previous_proof, previous=previous) == rollback
                and update.previous_manifest(previous_sha, previous_preview=26, previous_proof=previous_proof) == update_proof,
                'rollback evidence changed during regression')
        _validate_result(result, out, candidate_sha, previous_sha, previous_evidence=rollback,
                         previous_proof_sha256=proof_sha, development=development)
        unchanged('after_report_validation')
    except Exception as error:
        failure = dict(result if isinstance(result, dict) else {}, **metadata)
        failure.update(passed=False, stage='qualification', reason=type(error).__name__)
        if isinstance(error, CheckFailure):
            failure['check'] = str(error)
        _record_result(out, failure)
        raise
    qualified = dict(result, **metadata, binaries_unchanged=True, previous_evidence_unchanged=True)
    _record_result(out, qualified)
    return qualified


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('exe', type=Path, nargs='?')
    parser.add_argument('previous_pos', type=Path, nargs='?')
    parser.add_argument('out_pos', type=Path, nargs='?')
    parser.add_argument('--previous', dest='previous_opt', type=Path)
    parser.add_argument('--out', dest='out_opt', type=Path)
    parser.add_argument('--previous-proof', type=Path, help='existing .26 freeze.json; development regression only')
    parser.add_argument('--check-contracts', action='store_true', help='check Python contracts without running products')
    args = parser.parse_args(argv)
    if args.check_contracts:
        if any(getattr(args, key) is not None for key in ('exe', 'previous_pos', 'out_pos', 'previous_opt', 'out_opt', 'previous_proof')):
            parser.error('--check-contracts does not accept product/output arguments')
        return args
    if args.exe is None:
        parser.error('candidate exe is required')
    for key in ('previous', 'out'):
        positional, option = getattr(args, key + '_pos'), getattr(args, key + '_opt')
        if (positional is None) == (option is None):
            parser.error(f'provide {key} once, positionally or by --{key}')
        setattr(args, key, positional if option is None else option)
    return args


def main(argv=None):
    args = parse_args(argv)
    try:
        if args.check_contracts:
            result = contract_status()
            code = 0 if result['ready'] else 1
        else:
            result = suite(args.exe, args.previous, args.out, previous_proof=args.previous_proof)
            code = 0 if result['passed'] else 1
    except ContractsPending as error:
        result, code = dict(passed=False, stage='script_contracts', contracts=error.status, **_scope(args.previous_proof)), 1
    except Exception as error:
        result, code = dict(passed=False, stage='qualification', reason=type(error).__name__, **_scope(args.previous_proof)), 1
        if isinstance(error, CheckFailure):
            result['check'] = str(error)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return code


if __name__ == '__main__':
    raise SystemExit(main())
