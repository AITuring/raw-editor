#!/usr/bin/env python3
"""Run a bounded determinism & resilience matrix for one frozen material scope.

This tool deliberately measures only repeatability and fail-closed resilience
(thread counts, renamed/permuted input order, concurrent load, cancellation,
and OOM memory-gate enforcement).  It never changes quality thresholds or
converts a rejected run into an accepted one.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import random
import signal
import subprocess
import sys
import tempfile
import time

from common import (
    ACCEPTANCE,
    DATA,
    dataset_entry,
    dataset_files,
    read,
    repo_root,
    sha,
    valid_label,
    verify_binary,
    write,
)

HERE = Path(__file__).resolve().parent
MAX_THREADS = 8  # exclusive slot contract; higher requests would be capped.
ALL_OPTIONAL_SCENARIOS = (
    'order_permutation',
    'rename',
    'cache_budget',
    'concurrent_load',
    'cancellation',
    'oom',
    'provider_fallback',
)
SUPPORTED_SCENARIOS = (
    'threads',
    'order_permutation',
    'rename',
    'cache_budget',
    'concurrent_load',
    'cancellation',
    'oom',
)
# Progress-message substrings emitted by stitch_images at each stage; the
# fixture's cooperative cancel probe fires on the first matching message.
DEFAULT_CANCEL_STAGES = (
    'Loading and preparing images',
    'Finding image matches',
    'Determining stitching order',
    'Warping and blending images',
)
CANCEL_STOP_LIMIT_SECONDS = 5.0  # requirement 14.8
GIB = 1024 ** 3


def stable_signature(analysis):
    """Return verdict/output/source fields that must agree across runs.

    Timing, RSS and report paths are intentionally excluded: they are resource
    observations, not deterministic output.  Rejected runs remain rejected and
    are compared by the same contract as accepted runs.
    """
    qg = analysis.get('quality_gate') or {}
    sources = analysis.get('sources') or {}
    output = analysis.get('output') or {}
    checks = analysis.get('checks') or {}
    return {
        'status': analysis.get('status'),
        'acceptance_state': analysis.get('acceptance_state'),
        'checks': {key: checks.get(key) for key in sorted(checks)},
        'quality_gate': {
            'verdict': qg.get('verdict'),
            'roi_count': qg.get('roi_count'),
            'criteria': qg.get('criteria'),
            'unresolved_pixels': qg.get('unresolved_pixels'),
        },
        'closure': analysis.get('closure'),
        'outcome': analysis.get('outcome'),
        'sources': {key: sources.get(key) for key in (
            'inputs', 'report_sources', 'ordered', 'streamed', 'lending',
            'expected_skipped', 'covered_pixels', 'owned_pixels')},
        'output': {key: output.get(key) for key in (
            'width', 'height', 'bit_depth', 'alpha_preserved', 'written',
            'artifact_validation')},
        'output_sha256': analysis.get('output_sha256'),
    }


def signature_sha(signature):
    encoded = json.dumps(signature, ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode()
    return hashlib.sha256(encoded).hexdigest()


def compare_signatures(expected, actual):
    if expected == actual:
        return []
    failures = []
    keys = sorted(set(expected) | set(actual))
    for key in keys:
        if expected.get(key) != actual.get(key):
            failures.append({'field': key, 'expected': expected.get(key), 'actual': actual.get(key)})
    return failures


def classify_matrix_status(runs):
    """Separate a preflight/runner environment block from a determinism failure."""
    blocked = [run.get('blocking_reason') for run in runs]
    if runs and all(blocked):
        reasons = set(blocked)
        return 'blocked', (next(iter(reasons)) if len(reasons) == 1 else 'multiple_runner_blocks')
    return ('pass' if all(not run['mismatches'] for run in runs) else 'fail'), None


def parse_threads(value):
    values = []
    for token in value.split(','):
        try:
            thread_count = int(token)
        except ValueError as exc:
            raise argparse.ArgumentTypeError(f'invalid thread count: {token}') from exc
        if thread_count < 1 or thread_count > MAX_THREADS:
            raise argparse.ArgumentTypeError(
                f'threads must be between 1 and {MAX_THREADS} under the exclusive slot contract')
        if thread_count not in values:
            values.append(thread_count)
    if not values:
        raise argparse.ArgumentTypeError('at least one thread count is required')
    return values


def parse_scenarios(value):
    values = []
    for raw in value.split(','):
        token = raw.strip()
        if not token:
            continue
        if token not in SUPPORTED_SCENARIOS:
            raise argparse.ArgumentTypeError(
                f'unsupported scenario "{token}"; supported: {", ".join(SUPPORTED_SCENARIOS)}')
        if token not in values:
            values.append(token)
    if not values:
        raise argparse.ArgumentTypeError('at least one scenario is required')
    return values


def remaining_not_run(scenarios):
    selected = set(scenarios)
    return [item for item in ALL_OPTIONAL_SCENARIOS if item not in selected]


def build_renamed_clone_view(files, dest_dir, prefix='renamed_'):
    """Stage copy-on-write clones of every source under a new name.

    The harness only lists regular files, so symlinks cannot be used.  APFS
    clones (`cp -c`) share blocks with the originals, cost no extra space and
    never touch the source files.  A common prefix keeps the sorted order, so
    regression subsets still select the same photos.
    """
    dest_dir = Path(dest_dir)
    dest_dir.mkdir(parents=True, exist_ok=True)
    mapping = []
    for src in (Path(item).resolve() for item in files):
        if not src.is_file():
            raise ValueError(f'missing source file for rename view: {src}')
        alias = dest_dir / f'{prefix}{src.name}'
        subprocess.run(['cp', '-c', str(src), str(alias)], check=True)
        mapping.append({'copy': str(alias), 'source': str(src)})
    return mapping


def build_permuted_symlink_view(files, dest_dir, mode='reverse', seed=20261126):
    """Stage read-only symlinks with renamed/permuted order in a scratch dir.

    Kept for the unit tests of the old probe; the harness does not follow
    symlinks, so real runs use `build_renamed_clone_view` and the
    `RAW_EDITOR_STACK_TEST_INPUT_ORDER` harness override instead.
    """
    source_paths = [Path(item).resolve() for item in files]
    if not source_paths:
        raise ValueError('cannot build permuted symlink view from empty file list')
    for src in source_paths:
        if not src.is_file():
            raise ValueError(f'missing source file for permutation view: {src}')
    dest_dir = Path(dest_dir)
    dest_dir.mkdir(parents=True, exist_ok=True)
    ordered = list(source_paths)
    if mode == 'reverse':
        ordered.reverse()
    elif mode == 'shuffle':
        rng = random.Random(seed)
        rng.shuffle(ordered)
    else:
        raise ValueError(f'unknown permutation mode: {mode}')

    mapping = []
    width = max(4, len(str(len(ordered))))
    for index, src in enumerate(ordered):
        alias = dest_dir / f'perm_{index:0{width}d}_{src.name}'
        alias.symlink_to(src)
        mapping.append({'link': str(alias), 'target': str(src)})
    return mapping


def evaluate_cancellation_probe(exit_code, analysis, tiff_published, probe=None,
                                report=None, tmp_leftovers=None, sources_changed=None):
    """Validate that a cancelled run exits non-accepted without publishing output.

    With a cooperative probe (task 22) also check requirement 14.8: the cancel
    request was issued, the run stopped within 5 s, the Stack_Report names
    the cancellation, run temporaries are gone and Source_RAW bytes did not
    change.
    """
    mismatches = []
    if probe is not None:
        if not probe.get('requested'):
            mismatches.append({'field': 'cancellation.requested', 'expected': True, 'actual': False})
        stop = probe.get('stop_seconds')
        if stop is None or stop > CANCEL_STOP_LIMIT_SECONDS:
            mismatches.append({'field': 'cancellation.stop_seconds', 'expected': f'<= {CANCEL_STOP_LIMIT_SECONDS}', 'actual': stop})
        result = ((report or {}).get('degradation') or {}).get('result')
        reasons = [entry.get('reason') for entry in ((report or {}).get('degradation') or {}).get('entries') or []]
        if result != 'cancelled' and 'run_cancelled_by_user' not in reasons:
            mismatches.append({'field': 'cancellation.report_reason', 'expected': 'cancelled / run_cancelled_by_user', 'actual': result})
    if tmp_leftovers:
        mismatches.append({'field': 'cancellation.temporary_files', 'expected': [], 'actual': tmp_leftovers[:20]})
    if sources_changed:
        mismatches.append({'field': 'cancellation.source_raw_changed', 'expected': [], 'actual': sources_changed})
    state = (analysis or {}).get('acceptance_state') or (analysis or {}).get('status')
    if exit_code == 0:
        mismatches.append({'field': 'cancellation.exit_code', 'expected': 'non-zero', 'actual': exit_code})
    if state == 'accepted' or (analysis or {}).get('status') == 'quality_accepted':
        mismatches.append({'field': 'cancellation.state', 'expected': 'cancelled/non-accepted', 'actual': state})
    if tiff_published:
        mismatches.append({'field': 'cancellation.tiff_published', 'expected': False, 'actual': True})
    return mismatches


def evaluate_oom_probe(exit_code, analysis, tiff_published, tmp_leftovers=None):
    """Validate fail-closed memory-gate enforcement without publishing output."""
    mismatches = []
    if tmp_leftovers:
        mismatches.append({'field': 'oom.temporary_files', 'expected': [], 'actual': tmp_leftovers[:20]})
    status = (analysis or {}).get('status')
    state = (analysis or {}).get('acceptance_state')
    memory = (analysis or {}).get('memory') or {}
    exceeded = bool(memory.get('threshold_exceeded')) or state == 'resource_failed' or status == 'resource_failed'
    if exit_code == 0:
        mismatches.append({'field': 'oom.exit_code', 'expected': 'non-zero', 'actual': exit_code})
    if not exceeded:
        mismatches.append({
            'field': 'oom.resource_failed',
            'expected': True,
            'actual': {'status': status, 'acceptance_state': state, 'threshold_exceeded': memory.get('threshold_exceeded')},
        })
    if tiff_published or state == 'accepted':
        mismatches.append({'field': 'oom.tiff_published', 'expected': False, 'actual': True})
    return mismatches


def parse(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', required=True)
    parser.add_argument('--lane', required=True)
    parser.add_argument('--dataset', required=True)
    parser.add_argument('--subset')
    parser.add_argument('--scale', type=float, default=1)
    parser.add_argument('--label', required=True)
    parser.add_argument('--threads', type=parse_threads, default=[1, 2, 5, 8])
    parser.add_argument('--repeat', type=int, default=2)
    parser.add_argument(
        '--scenarios',
        type=parse_scenarios,
        default=['threads'],
        help=f'comma-separated scenarios from: {", ".join(SUPPORTED_SCENARIOS)}',
    )
    parser.add_argument('--cancel-after-seconds', type=float, default=5.0,
                        help='legacy kill-based probe only (--cancel-mode kill)')
    parser.add_argument('--cancel-mode', choices=('cooperative', 'kill'), default='cooperative')
    parser.add_argument('--cancel-stages', default=','.join(DEFAULT_CANCEL_STAGES),
                        help='comma-separated progress-message substrings to cancel at')
    parser.add_argument('--oom-threshold-bytes', default=str(4 * GIB),
                        help='comma-separated thresholds; requirement 14.2 clamps below 4 GiB')
    parser.add_argument('--input-orders', default='reverse,shuffle:1,shuffle:2,shuffle:3',
                        help='order_permutation variants: reverse and/or shuffle:<seed>')
    parser.add_argument('--companion-dataset', default='sleeping')
    parser.add_argument('--companion-subset', default='sleeping-9-6479')
    parser.add_argument('--companion-scale', type=float, default=0.5)
    parser.add_argument('--burners', type=int, default=4)
    parser.add_argument('--expected-output-sha256',
                        help='every run must produce this TIFF (e.g. an existing D5 output); allows --repeat 1')
    parser.add_argument('--dry-run', action='store_true')
    args = parser.parse_args(argv)
    for label in (args.binary, args.lane, args.label):
        valid_label(label)
    if args.repeat < (1 if args.expected_output_sha256 else 2):
        parser.error('--repeat must be at least 2 (1 with --expected-output-sha256)')
    if not 0 < args.scale <= 1:
        parser.error('--scale must be in (0, 1]')
    if args.cancel_after_seconds <= 0:
        parser.error('--cancel-after-seconds must be positive')
    try:
        args.oom_thresholds = [int(token) for token in args.oom_threshold_bytes.split(',') if token.strip()]
        args.input_order_list = [token.strip() for token in args.input_orders.split(',') if token.strip()]
        for token in args.input_order_list:
            if token != 'reverse':
                kind, _, seed = token.partition(':')
                if kind != 'shuffle':
                    raise ValueError(f'unknown input order {token}')
                int(seed)
    except ValueError as exc:
        parser.error(str(exc))
    if not args.oom_thresholds or any(value <= 0 for value in args.oom_thresholds):
        parser.error('--oom-threshold-bytes must be positive')
    args.cancel_stage_list = [token.strip() for token in args.cancel_stages.split(',') if token.strip()]
    if args.burners < 0:
        parser.error('--burners must be >= 0')
    dataset_entry(args.dataset)
    return args


def _has_published_tiff(output_dir):
    run_dir = Path(output_dir) / 'run'
    if not run_dir.is_dir():
        return False
    return any(p.is_file() and p.stat().st_size > 0 for p in run_dir.glob('*.tiff'))


def run_once(args, root, output, thread_count, repeat, exclusive=True, extra_env=None, tag=None,
             harness_env=None):
    """Run one material through run.py.

    `extra_env` changes the driver process environment (RAYON_NUM_THREADS,
    TMPDIR, RAW_EDITOR_FOCUS_STACK_DATA_ROOT); `harness_env` is forwarded with
    run.py `--env`, which only admits unprotected RAW_EDITOR_* keys.
    """
    label_suffix = tag or f't{thread_count}-r{repeat}'
    command = [sys.executable, str(HERE / 'run.py'), '--binary', args.binary,
               '--lane', args.lane, '--dataset', args.dataset, '--scale', str(args.scale),
               '--label', f'{args.label}-{label_suffix}', '--out', str(output)]
    if exclusive:
        command.append('--exclusive')
    if args.subset:
        command += ['--subset', args.subset]
    for key, value in (harness_env or {}).items():
        command += ['--env', f'{key}={value}']
    env = dict(os.environ, RAYON_NUM_THREADS=str(thread_count))
    if extra_env:
        env.update(extra_env)
    log_path = output.with_suffix('.driver.log')
    started = time.time()
    with log_path.open('x') as log:
        exit_code = subprocess.run(command, cwd=root, env=env, stdout=log,
                                   stderr=subprocess.STDOUT).returncode
    driver_output = log_path.read_text(errors='replace')
    blocking_reason = None
    if 'could not start command with required nice priority' in driver_output:
        blocking_reason = 'required_nice_priority_unavailable'
    analysis_path = output / 'analysis.json'
    analysis = read(analysis_path) if analysis_path.is_file() else {
        'status': 'missing_analysis', 'checks': {}, 'output_sha256': None}
    return {
        'scenario': tag or 'threads',
        'thread_count': thread_count,
        'repeat': repeat,
        'directory': str(output),
        'driver_exit_code': exit_code,
        'blocking_reason': blocking_reason,
        'wall_seconds': time.time() - started,
        'analysis': analysis,
        'signature': stable_signature(analysis),
    }


def _blocking_reason(driver_log):
    text = Path(driver_log).read_text(errors='replace') if Path(driver_log).is_file() else ''
    if 'could not start command with required nice priority' in text:
        return 'required_nice_priority_unavailable'
    return None


def _scratch_tmp(directory, name):
    path = Path(directory) / 'tmp' / name
    path.mkdir(parents=True, exist_ok=False)
    return path


def _tmp_leftovers(path):
    return sorted(str(item.relative_to(path)) for item in Path(path).rglob('*'))


def _source_digests(args):
    _entry, files = dataset_files(args.dataset, args.subset)
    return {str(path): sha(path) for path in files}


def _changed_sources(before, after):
    return sorted(path for path in before if before[path] != after.get(path))


def _latest_stack_report(output_dir):
    reports = sorted((Path(output_dir) / 'run').glob('*stack-reports/stack-report-*.json'),
                     key=lambda item: item.stat().st_mtime)
    return read(reports[-1]) if reports else {}


def _signature_probe(args, root, directory, baseline, scenario, tag, thread_count=None,
                     extra_env=None, harness_env=None, exclusive=True, extra=None):
    """Run one variant and compare its stable signature with the thread baseline."""
    thread_count = thread_count or args.threads[-1]
    out_dir = directory / f'{args.dataset}-{tag}'
    run = run_once(args, root, out_dir, thread_count, 1, exclusive=exclusive, extra_env=extra_env,
                   tag=tag, harness_env=harness_env)
    run['scenario'] = scenario
    run['mismatches'] = compare_signatures(baseline, run['signature']) if baseline is not None else []
    if run['blocking_reason']:
        run['mismatches'].append({'field': 'runner.blocking_reason', 'expected': None, 'actual': run['blocking_reason']})
    run['signature_sha256'] = signature_sha(run['signature'])
    run['output_sha256'] = run['analysis'].get('output_sha256')
    run['analysis'] = {key: run['analysis'].get(key) for key in ('status', 'acceptance_state', 'output_sha256')}
    if extra:
        run.update(extra)
    return run


def run_order_permutation_probes(args, root, directory, baseline):
    """Requirement 14.6: the same inputs in another import order give the same output."""
    orders = args.input_order_list
    return [
        _signature_probe(args, root, directory, baseline, 'order_permutation',
                         'order-' + order.replace(':', '-'),
                         harness_env={'RAW_EDITOR_STACK_TEST_INPUT_ORDER': order},
                         extra={'input_order': order})
        for order in orders
    ]


def run_rename_probe(args, root, directory, baseline):
    """Same bytes under other file names (APFS clones in a scratch data root)."""
    entry, files = dataset_files(args.dataset)
    staging = directory / 'rename-view'
    folders = [entry['directory']] if 'directory' in entry else entry['directories']
    mapping = []
    for folder in folders:
        folder_files = [item for item in files if Path(item).parent == DATA / folder]
        mapping += build_renamed_clone_view(folder_files, staging / folder)
    ref_name = entry.get('referenceOutput')
    if ref_name and (DATA / folders[0] / ref_name).is_file():
        subprocess.run(['cp', '-c', str(DATA / folders[0] / ref_name), str(staging / folders[0] / ref_name)], check=True)
    try:
        return _signature_probe(args, root, directory, baseline, 'rename', 'rename',
                                extra_env={'RAW_EDITOR_FOCUS_STACK_DATA_ROOT': str(staging)},
                                extra={'renamed_files': len(mapping), 'prefix': 'renamed_'})
    finally:
        for item in mapping:
            Path(item['copy']).unlink(missing_ok=True)


def run_cache_budget_probe(args, root, directory, baseline):
    """Requirement 14.5/14.6: minimal cache budgets (evict everything) keep the bytes."""
    budgets = {
        'RAW_EDITOR_STACK_SOURCE_RENDER_CACHE_MAX_BYTES': '1',
        'RAW_EDITOR_STACK_NATIVE_FUSION_CACHE_MAX_BYTES': '0',
    }
    return _signature_probe(args, root, directory, baseline, 'cache_budget', 'cache-min',
                            harness_env=budgets, extra={'budgets': budgets})


def run_cooperative_cancellation_probes(args, root, directory):
    """Requirement 14.7/14.8 through the app's own cancel signal (newer generation)."""
    results = []
    for index, stage in enumerate(args.cancel_stage_list, start=1):
        out_dir = directory / f'{args.dataset}-cancel-{index}'
        tmp = _scratch_tmp(directory, f'cancel-{index}')
        probe_path = directory / f'cancel-{index}.probe.json'
        before = _source_digests(args)
        run = run_once(args, root, out_dir, args.threads[-1], 1, tag=f'cancel-{index}',
                       extra_env={'TMPDIR': str(tmp)},
                       harness_env={'RAW_EDITOR_STACK_TEST_CANCEL_ON_PROGRESS': stage,
                                    'RAW_EDITOR_STACK_TEST_CANCEL_PROBE_JSON': str(probe_path)})
        after = _source_digests(args)
        probe = read(probe_path) if probe_path.is_file() else {}
        report = _latest_stack_report(out_dir)
        tiff_published = _has_published_tiff(out_dir)
        leftovers = _tmp_leftovers(tmp)
        mismatches = (
            [{'field': 'runner.blocking_reason', 'expected': None, 'actual': run['blocking_reason']}]
            if run['blocking_reason']
            else evaluate_cancellation_probe(run['driver_exit_code'], run['analysis'], tiff_published,
                                             probe=probe, report=report, tmp_leftovers=leftovers,
                                             sources_changed=_changed_sources(before, after))
        )
        results.append({
            'scenario': 'cancellation',
            'mode': 'cooperative_generation',
            'stage': stage,
            'directory': str(out_dir),
            'driver_exit_code': run['driver_exit_code'],
            'blocking_reason': run['blocking_reason'],
            'wall_seconds': run['wall_seconds'],
            'probe': probe,
            'report_result': (report.get('degradation') or {}).get('result'),
            'tiff_published': tiff_published,
            'temporary_leftovers': leftovers[:20],
            'mismatches': mismatches,
        })
    return results


def run_oom_probes(args, root, directory):
    """Requirement 14.3: exceeding the configured memory threshold fails closed."""
    bin_dir, _ = verify_binary(args.binary)
    results = []
    for index, threshold in enumerate(args.oom_thresholds, start=1):
        out_dir = directory / f'{args.dataset}-oom-{index}'
        out_dir.mkdir(parents=True, exist_ok=False)
        tmp = _scratch_tmp(directory, f'oom-{index}')
        command = [
            sys.executable, str(HERE / 'slot.py'), 'exclusive',
            '--lane', args.lane, '--what', f'{args.dataset} oom_probe {threshold}', '--',
            'node', str(root / 'tests/focus-stack-regression.mjs'),
            '--dataset', args.dataset, '--scale', f'{args.scale:g}',
            '--write-output', '--label', f'{args.lane}-{args.label}-oom-{index}',
            '--out-dir', str(out_dir / 'run'),
            '--binary', str(bin_dir / 'native-process-wrapper.py'),
        ]
        if args.subset:
            command += ['--subset', args.subset]
        env = dict(
            os.environ,
            RAW_EDITOR_FOCUS_STACK_DATA_ROOT=str(DATA),
            RAW_EDITOR_STACK_MEMORY_THRESHOLD_BYTES=str(threshold),
            RAYON_NUM_THREADS=str(args.threads[-1]),
            TMPDIR=str(tmp),
        )
        log_path = out_dir.with_suffix('.driver.log')
        started = time.time()
        with log_path.open('x') as log:
            exit_code = subprocess.run(command, cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT).returncode
        blocking_reason = _blocking_reason(log_path)
        report = _latest_stack_report(out_dir)
        res = report.get('resources') or {}
        exceeded = bool(res.get('memory_threshold_exceeded'))
        pseudo_analysis = {
            'status': 'resource_failed' if exceeded else 'rejected',
            'acceptance_state': 'resource_failed' if exceeded else 'rejected',
            'memory': {'threshold_exceeded': exceeded},
        }
        tiff_published = _has_published_tiff(out_dir)
        leftovers = _tmp_leftovers(tmp)
        mismatches = (
            [{'field': 'runner.blocking_reason', 'expected': None, 'actual': blocking_reason}]
            if blocking_reason
            else evaluate_oom_probe(exit_code, pseudo_analysis, tiff_published, tmp_leftovers=leftovers)
        )
        if not blocking_reason and res.get('memory_threshold_source') != 'user_configured':
            mismatches.append({'field': 'oom.threshold_source', 'expected': 'user_configured',
                               'actual': res.get('memory_threshold_source')})
        results.append({
            'scenario': 'oom',
            'requested_threshold_bytes': threshold,
            'effective_threshold_bytes': res.get('memory_threshold_bytes'),
            'threshold_source': res.get('memory_threshold_source'),
            'peak_rss_bytes': res.get('peak_rss_bytes'),
            'directory': str(out_dir),
            'driver_exit_code': exit_code,
            'blocking_reason': blocking_reason,
            'wall_seconds': time.time() - started,
            'tiff_published': tiff_published,
            'temporary_leftovers': leftovers[:20],
            'mismatches': mismatches,
        })
    return results


def run_concurrent_load_probe(args, root, directory, baseline):
    """Requirement 14.6 under load: a second real stitch plus CPU burners.

    The probe run holds the exclusive slot; the companion stitch and burners
    run inside that window without a slot of their own, so nothing else on
    the machine competes with the measurement.
    """
    bin_dir, _ = verify_binary(args.binary)
    companion_dir = directory / f'{args.companion_dataset}-companion'
    companion_dir.mkdir(parents=True, exist_ok=False)
    companion_command = [
        'nice', '-n', '10', 'node', str(root / 'tests/focus-stack-regression.mjs'),
        '--dataset', args.companion_dataset, '--scale', f'{args.companion_scale:g}',
        '--write-output', '--label', f'{args.lane}-{args.label}-companion',
        '--out-dir', str(companion_dir / 'run'),
        '--binary', str(bin_dir / 'native-process-wrapper.py'),
    ]
    if args.companion_subset:
        companion_command += ['--subset', args.companion_subset]
    companion_env = dict(os.environ, RAW_EDITOR_FOCUS_STACK_DATA_ROOT=str(DATA), RAYON_NUM_THREADS='4')
    burner_code = ('import hashlib, time\n'
                   'end = time.time() + 6 * 3600\n'
                   'b = b"x" * (8 << 20)\n'
                   'while time.time() < end:\n'
                   '    hashlib.sha256(b).digest()\n')
    started_load = []
    stop = {'flag': False}

    def start_load():
        # Wait until the probe run owns the exclusive slot.
        deadline = time.time() + 3600
        while time.time() < deadline and not stop['flag']:
            holder = ACCEPTANCE / '.slots' / 'run.json'
            if holder.is_file() and f'{args.label}-concurrent' in holder.read_text(errors='replace'):
                break
            time.sleep(2)
        if stop['flag']:
            return
        log = (companion_dir / 'companion.log').open('x')
        started_load.append(subprocess.Popen(companion_command, cwd=root, env=companion_env,
                                             stdout=log, stderr=subprocess.STDOUT))
        for _ in range(args.burners):
            started_load.append(subprocess.Popen([sys.executable, '-c', burner_code]))

    import threading
    loader = threading.Thread(target=start_load, daemon=True)
    loader.start()
    try:
        run = _signature_probe(args, root, directory, baseline, 'concurrent_load', 'concurrent',
                               thread_count=min(5, args.threads[-1]),
                               extra={'companion': {'dataset': args.companion_dataset,
                                                    'subset': args.companion_subset,
                                                    'scale': args.companion_scale},
                                      'burners': args.burners})
    finally:
        stop['flag'] = True
        loader.join(timeout=10)
        for proc in started_load:
            if proc.poll() is None:
                proc.terminate()
        for proc in started_load:
            try:
                proc.wait(timeout=30)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
    run['load_started'] = bool(started_load)
    if not started_load:
        run['mismatches'].append({'field': 'concurrent_load.started', 'expected': True, 'actual': False})
    return run


def run_kill_cancellation_probe(args, root, directory):
    out_dir = directory / f'{args.dataset}-cancel-probe'
    command = [
        sys.executable, str(HERE / 'run.py'), '--binary', args.binary,
        '--lane', args.lane, '--dataset', args.dataset, '--scale', str(args.scale),
        '--label', f'{args.label}-cancel', '--out', str(out_dir), '--exclusive',
    ]
    if args.subset:
        command += ['--subset', args.subset]
    log_path = out_dir.with_suffix('.driver.log')
    started = time.time()
    with log_path.open('x') as log:
        proc = subprocess.Popen(command, cwd=root, stdout=log, stderr=subprocess.STDOUT)
        try:
            proc.wait(timeout=args.cancel_after_seconds)
        except subprocess.TimeoutExpired:
            proc.send_signal(signal.SIGTERM)
            proc.wait(timeout=60)
    driver_output = log_path.read_text(errors='replace')
    blocking_reason = (
        'required_nice_priority_unavailable'
        if 'could not start command with required nice priority' in driver_output
        else None
    )
    analysis_path = out_dir / 'analysis.json'
    analysis = read(analysis_path) if analysis_path.is_file() else {}
    tiff_published = _has_published_tiff(out_dir)
    mismatches = (
        [{'field': 'runner.blocking_reason', 'expected': None, 'actual': blocking_reason}]
        if blocking_reason
        else evaluate_cancellation_probe(proc.returncode, analysis, tiff_published)
    )
    return {
        'scenario': 'cancellation',
        'directory': str(out_dir),
        'driver_exit_code': proc.returncode,
        'blocking_reason': blocking_reason,
        'wall_seconds': time.time() - started,
        'tiff_published': tiff_published,
        'mismatches': mismatches,
    }


def main(argv=None):
    args = parse(argv)
    root = repo_root()
    _binary, build = verify_binary(args.binary)
    entry = dataset_entry(args.dataset)
    not_run = remaining_not_run(args.scenarios)
    if args.dry_run:
        print(json.dumps({
            'schema': 1,
            'dataset': args.dataset,
            'subset': args.subset,
            'scale': args.scale,
            'threads': args.threads,
            'repeat': args.repeat,
            'scenarios': args.scenarios,
            'exclusive': True,
            'input_order_policy': entry.get('inputOrder', 'sorted'),
            'not_run': not_run,
        }, ensure_ascii=False))
        return 0
    directory = ACCEPTANCE / args.lane / f'determinism-{args.label}'
    directory.mkdir(parents=True, exist_ok=False)
    result = {
        'schema': 1,
        'status': 'running',
        'dataset': args.dataset,
        'subset': args.subset,
        'scale': args.scale,
        'threads': args.threads,
        'repeat': args.repeat,
        'scenarios': args.scenarios,
        'exclusive': True,
        'input_order_policy': entry.get('inputOrder', 'sorted'),
        'binary': args.binary,
        'binary_sha256': build['sha256'],
        'manifest_path': str((root / 'tests/acceptance/focus-stack-datasets.json').resolve()),
        'manifest_sha256': sha(root / 'tests/acceptance/focus-stack-datasets.json'),
        'not_run': not_run,
        'runs': [],
        'scenario_results': {},
        'started_epoch': time.time(),
    }
    write(directory / 'determinism.json', result)
    baseline = None
    if 'threads' in args.scenarios:
        for thread_count in args.threads:
            for repeat in range(1, args.repeat + 1):
                output = directory / f'{args.dataset}-t{thread_count}-r{repeat}'
                run = run_once(args, root, output, thread_count, repeat)
                run['mismatches'] = compare_signatures(baseline, run['signature']) if baseline is not None else []
                if (run['analysis'].get('status') in ('missing_analysis', 'analysis_error', 'not_run')
                        or run['analysis'].get('acceptance_state') == 'not_run'):
                    run['mismatches'].append({
                        'field': 'analysis.status',
                        'expected': 'a terminal run status',
                        'actual': run['analysis'].get('acceptance_state') or run['analysis'].get('status'),
                    })
                if baseline is None:
                    baseline = run['signature']
                run['signature_sha256'] = signature_sha(run['signature'])
                run['analysis'] = {
                    'status': run['analysis'].get('status'),
                    'quality_gate': run['analysis'].get('quality_gate'),
                    'output_sha256': run['analysis'].get('output_sha256'),
                    'checks': run['analysis'].get('checks'),
                }
                result['runs'].append(run)
                write(directory / 'determinism.json', result)

    scenario_probes = []

    def record(name, probes):
        probes = probes if isinstance(probes, list) else [probes]
        result['scenario_results'][name] = probes
        scenario_probes.extend(probes)
        write(directory / 'determinism.json', result)

    if 'order_permutation' in args.scenarios:
        record('order_permutation', run_order_permutation_probes(args, root, directory, baseline))
    if 'rename' in args.scenarios:
        record('rename', run_rename_probe(args, root, directory, baseline))
    if 'cache_budget' in args.scenarios:
        record('cache_budget', run_cache_budget_probe(args, root, directory, baseline))
    if 'concurrent_load' in args.scenarios:
        record('concurrent_load', run_concurrent_load_probe(args, root, directory, baseline))
    if 'cancellation' in args.scenarios:
        record('cancellation', run_cooperative_cancellation_probes(args, root, directory)
               if args.cancel_mode == 'cooperative' else run_kill_cancellation_probe(args, root, directory))
    if 'oom' in args.scenarios:
        record('oom', run_oom_probes(args, root, directory))

    if args.expected_output_sha256:
        result['expected_output_sha256'] = args.expected_output_sha256
        for check in result['runs'] + scenario_probes:
            if check.get('scenario') in ('cancellation', 'oom') or check.get('blocking_reason'):
                continue
            actual = check.get('output_sha256') or (check.get('analysis') or {}).get('output_sha256')
            if actual != args.expected_output_sha256:
                check['mismatches'].append({'field': 'output_sha256', 'expected': args.expected_output_sha256,
                                            'actual': actual})
        write(directory / 'determinism.json', result)
    result['baseline_signature_sha256'] = signature_sha(baseline or {})
    all_checks = result['runs'] + scenario_probes
    result['status'], blocked_reason = classify_matrix_status(all_checks)
    result['native_runs_started'] = not (result['status'] == 'blocked')
    if blocked_reason:
        result['blocked_reason'] = blocked_reason
    result['ended_epoch'] = time.time()
    write(directory / 'determinism.json', result)
    print(json.dumps({'matrix': str(directory / 'determinism.json'), 'status': result['status']}, ensure_ascii=False), flush=True)
    return 0 if result['status'] == 'pass' else 1


if __name__ == '__main__':
    sys.exit(main())
