#!/usr/bin/env node
// Places the `3pino-works` CLI binary in app/src-tauri/binaries/ for Tauri's externalBin.
//
//   node scripts/prepare-cli.mjs            Build the real release CLI and copy it (used by tauri build / dev)
//   node scripts/prepare-cli.mjs --stub     Write an empty placeholder only (for cargo test / clippy / check)
//   options: --target <triple>              Defaults to TAURI_ENV_TARGET_TRIPLE, or rustc's host triple
//
// Note: --stub produces a 0-byte file and must never be bundled. release.yml checks binary size and --version.

import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const CLI_DIR = join(REPO_ROOT, 'crates', 'cli');
const CLI_MANIFEST = join('crates', 'cli', 'Cargo.toml');
const APP_BINARIES = join(REPO_ROOT, 'app', 'src-tauri', 'binaries');

export function parseArgs(argv, env = {}) {
  let stub = false;
  let target = null;
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--stub') {
      stub = true;
    } else if (arg === '--target') {
      i += 1;
      if (!argv[i] || argv[i].startsWith('--')) {
        throw new Error('--target requires a value');
      }
      target = argv[i];
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  if (target === null && env.TAURI_ENV_TARGET_TRIPLE) {
    target = env.TAURI_ENV_TARGET_TRIPLE;
  }
  return { stub, target };
}

export function hostTripleFrom(rustcVerbose) {
  const line = rustcVerbose.split('\n').find((l) => l.startsWith('host: '));
  if (!line) {
    throw new Error('host line missing from rustc -vV');
  }
  return line.slice('host: '.length).trim();
}

export function isWindowsTriple(triple) {
  return triple.includes('windows');
}

export function sidecarFileName(triple) {
  return `3pino-works-${triple}${isWindowsTriple(triple) ? '.exe' : ''}`;
}

export function builtCliName(triple) {
  return `3pino-works${isWindowsTriple(triple) ? '.exe' : ''}`;
}

/**
 * The cargo arguments which build the CLI.
 *
 * On Windows (MSVC) the CLI links the C runtime statically, so that it starts on a Windows without the Visual C++
 * runtime. Given to this build only: in a .cargo/config.toml it could reach the app's own build too. cargo ignores it
 * when RUSTFLAGS is set, so release.yml checks what the built CLI imports.
 */
export function cargoArgs(triple) {
  const args = ['build', '--release', '--manifest-path', CLI_MANIFEST, '--locked', '--target', triple];
  if (triple.endsWith('-windows-msvc')) {
    args.push('--config', `target.${triple}.rustflags=["-Ctarget-feature=+crt-static"]`);
  }
  return args;
}

export function plan({
  stub,
  target,
  host,
  cargoTargetDir,
  appBinaries = APP_BINARIES,
  cliDir = CLI_DIR,
}) {
  const triple = target ?? host;
  const dest = join(appBinaries, sidecarFileName(triple));
  if (stub) {
    return { mode: 'stub', triple, dest };
  }
  const targetDir = cargoTargetDir ?? join(cliDir, 'target');
  return {
    mode: 'real',
    triple,
    dest,
    cargo: cargoArgs(triple),
    source: join(targetDir, triple, 'release', builtCliName(triple)),
  };
}

export function run(argv, env, io = defaultIo()) {
  const args = parseArgs(argv, env);
  const host = args.target ? null : hostTripleFrom(io.rustcVerbose());
  const p = plan({
    stub: args.stub,
    target: args.target,
    host: host ?? args.target,
    cargoTargetDir: env.CARGO_TARGET_DIR ? resolve(REPO_ROOT, env.CARGO_TARGET_DIR) : undefined,
  });
  io.mkdirp(dirname(p.dest));
  if (p.mode === 'stub') {
    io.writeEmpty(p.dest);
    io.log(`stub written (not a real binary): ${p.dest}`);
    return p;
  }
  const status = io.cargo(p.cargo);
  if (status !== 0) {
    throw new Error(`cargo build failed (exit code ${status})`);
  }
  if (!io.exists(p.source)) {
    throw new Error(`built CLI not found: ${p.source}`);
  }
  io.copy(p.source, p.dest);
  io.log(`CLI copied: ${p.dest}`);
  return p;
}

function defaultIo() {
  return {
    rustcVerbose: () => {
      const r = spawnSync('rustc', ['-vV'], { encoding: 'utf8' });
      if (r.status !== 0) {
        throw new Error('rustc -vV failed (is Rust installed?)');
      }
      return r.stdout;
    },
    cargo: (args) => {
      const r = spawnSync('cargo', args, { cwd: REPO_ROOT, stdio: 'inherit' });
      return r.status ?? 1;
    },
    exists: (path) => existsSync(path),
    copy: (from, to) => copyFileSync(from, to),
    mkdirp: (dir) => mkdirSync(dir, { recursive: true }),
    writeEmpty: (path) => writeFileSync(path, ''),
    log: (message) => console.log(message),
  };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    run(process.argv.slice(2), process.env);
  } catch (error) {
    console.error(`prepare-cli: ${error.message}`);
    process.exit(1);
  }
}
