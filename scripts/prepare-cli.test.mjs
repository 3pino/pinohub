// node --test scripts/prepare-cli.test.mjs
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  builtCliName,
  cargoArgs,
  hostTripleFrom,
  isWindowsTriple,
  parseArgs,
  plan,
  run,
  sidecarFileName,
} from './prepare-cli.mjs';

const RUSTC_VV = 'rustc 1.95.0\nbinary: rustc\nhost: x86_64-unknown-linux-gnu\nrelease: 1.95.0\n';

function fakeIo({ cargoStatus = 0 } = {}) {
  const calls = { cargo: [], copy: [], writeEmpty: [], mkdirp: [], logs: [] };
  const existing = new Set();
  return {
    calls,
    existing,
    io: {
      rustcVerbose: () => RUSTC_VV,
      cargo: (args) => {
        calls.cargo.push(args);
        return cargoStatus;
      },
      exists: (path) => existing.has(path),
      copy: (from, to) => {
        calls.copy.push([from, to]);
      },
      mkdirp: (dir) => calls.mkdirp.push(dir),
      writeEmpty: (path) => calls.writeEmpty.push(path),
      log: (message) => calls.logs.push(message),
    },
  };
}

test('parseArgs reads --stub and --target and rejects unknown arguments', () => {
  assert.deepEqual(parseArgs([], {}), { stub: false, target: null });
  assert.deepEqual(parseArgs(['--stub'], {}), { stub: true, target: null });
  assert.deepEqual(parseArgs(['--target', 'x86_64-pc-windows-msvc'], {}), {
    stub: false,
    target: 'x86_64-pc-windows-msvc',
  });
  assert.throws(() => parseArgs(['--bogus'], {}), /unknown argument/);
  assert.throws(() => parseArgs(['--target'], {}), /requires a value/);
  assert.throws(() => parseArgs(['--target', '--stub'], {}), /requires a value/);
});

test('an explicit --target wins over TAURI_ENV_TARGET_TRIPLE, which wins over the host', () => {
  assert.equal(
    parseArgs([], { TAURI_ENV_TARGET_TRIPLE: 'aarch64-unknown-linux-gnu' }).target,
    'aarch64-unknown-linux-gnu',
  );
  assert.equal(
    parseArgs(['--target', 'x86_64-pc-windows-msvc'], { TAURI_ENV_TARGET_TRIPLE: 'aarch64-unknown-linux-gnu' })
      .target,
    'x86_64-pc-windows-msvc',
  );
});

test('the host triple is read from rustc -vV', () => {
  assert.equal(hostTripleFrom(RUSTC_VV), 'x86_64-unknown-linux-gnu');
  assert.throws(() => hostTripleFrom('rustc 1.95.0\n'), /host line missing/);
});

test('Windows triples get .exe in both the sidecar and the built file names', () => {
  assert.equal(isWindowsTriple('x86_64-pc-windows-msvc'), true);
  assert.equal(isWindowsTriple('x86_64-unknown-linux-gnu'), false);
  assert.equal(sidecarFileName('x86_64-pc-windows-msvc'), '3pino-works-x86_64-pc-windows-msvc.exe');
  assert.equal(sidecarFileName('x86_64-unknown-linux-gnu'), '3pino-works-x86_64-unknown-linux-gnu');
  assert.equal(builtCliName('x86_64-pc-windows-msvc'), '3pino-works.exe');
  assert.equal(builtCliName('x86_64-unknown-linux-gnu'), '3pino-works');
});

test('plan: a real build uses crates/cli/Cargo.toml with --locked and copies to the sidecar name', () => {
  const p = plan({
    stub: false,
    target: 'x86_64-pc-windows-msvc',
    host: 'x86_64-unknown-linux-gnu',
    cargoTargetDir: '/t',
    appBinaries: '/app/binaries',
    cliDir: '/repo/crates/cli',
  });
  assert.equal(p.mode, 'real');
  assert.deepEqual(p.cargo, cargoArgs('x86_64-pc-windows-msvc'));
  assert.equal(p.source, '/t/x86_64-pc-windows-msvc/release/3pino-works.exe');
  assert.equal(p.dest, '/app/binaries/3pino-works-x86_64-pc-windows-msvc.exe');
});

test('only the Windows MSVC CLI links the C runtime statically', () => {
  const plain = (triple) => [
    'build', '--release', '--manifest-path', 'crates/cli/Cargo.toml', '--locked', '--target', triple,
  ];
  assert.deepEqual(cargoArgs('x86_64-pc-windows-msvc'), [
    ...plain('x86_64-pc-windows-msvc'),
    '--config', 'target.x86_64-pc-windows-msvc.rustflags=["-Ctarget-feature=+crt-static"]',
  ]);
  for (const triple of ['x86_64-unknown-linux-gnu', 'x86_64-pc-windows-gnu']) {
    assert.deepEqual(cargoArgs(triple), plain(triple));
  }
});

test('plan: the stub mode never runs cargo', () => {
  const p = plan({ stub: true, target: null, host: 'x86_64-unknown-linux-gnu', appBinaries: '/a' });
  assert.equal(p.mode, 'stub');
  assert.equal(p.dest, '/a/3pino-works-x86_64-unknown-linux-gnu');
  assert.equal(p.cargo, undefined);
});

test('run --stub writes an empty placeholder at the host name and does not call cargo', () => {
  const { io, calls } = fakeIo();
  const p = run(['--stub'], {}, io);
  assert.equal(p.mode, 'stub');
  assert.equal(calls.cargo.length, 0);
  assert.equal(calls.copy.length, 0);
  assert.equal(calls.writeEmpty.length, 1);
  assert.match(calls.writeEmpty[0], /3pino-works-x86_64-unknown-linux-gnu$/);
});

test('run (real) builds the CLI and copies it over the sidecar', () => {
  const { io, calls, existing } = fakeIo();
  const probe = plan({ stub: false, target: 'x86_64-unknown-linux-gnu', host: 'x', cargoTargetDir: undefined });
  existing.add(probe.source);
  const p = run(['--target', 'x86_64-unknown-linux-gnu'], {}, io);
  assert.equal(calls.cargo.length, 1);
  assert.deepEqual(calls.cargo[0], [
    'build',
    '--release',
    '--manifest-path',
    'crates/cli/Cargo.toml',
    '--locked',
    '--target',
    'x86_64-unknown-linux-gnu',
  ]);
  assert.deepEqual(calls.copy, [[probe.source, p.dest]]);
});

test('run (real) fails when cargo fails, and never copies a stale file', () => {
  const { io, calls } = fakeIo({ cargoStatus: 101 });
  assert.throws(() => run(['--target', 'x86_64-unknown-linux-gnu'], {}, io), /cargo build failed/);
  assert.equal(calls.copy.length, 0);
});

test('run (real) fails when cargo succeeded but the built CLI is missing', () => {
  const { io, calls } = fakeIo();
  assert.throws(() => run(['--target', 'x86_64-unknown-linux-gnu'], {}, io), /built CLI not found/);
  assert.equal(calls.copy.length, 0);
});

test('CARGO_TARGET_DIR is respected for the built CLI location', () => {
  const { io, calls, existing } = fakeIo();
  const probe = plan({ stub: false, target: 'x86_64-pc-windows-msvc', host: 'x', cargoTargetDir: undefined });
  const custom = plan({ stub: false, target: 'x86_64-pc-windows-msvc', host: 'x', cargoTargetDir: '/custom' });
  existing.add(custom.source);
  run(['--target', 'x86_64-pc-windows-msvc'], { CARGO_TARGET_DIR: '/custom' }, io);
  assert.equal(calls.copy.length, 1);
  assert.notEqual(probe.source, custom.source);
});
