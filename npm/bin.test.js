'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');
const packageJson = require('../package.json');
const serverJson = require('../server.json');
const { resolveBinary, targetFor } = require('./bin');

test('package and MCP identities stay aligned', () => {
  assert.equal(packageJson.name, 'weavatrix-git');
  assert.equal(packageJson.mcpName, 'io.github.sergii-ziborov/weavatrix-git');
  assert.equal(serverJson.name, packageJson.mcpName);
  assert.equal(serverJson.version, packageJson.version);
  assert.equal(serverJson.packages[0].identifier, packageJson.name);
  assert.equal(serverJson.packages[0].version, packageJson.version);
});

test('native target selection covers the five published platforms', () => {
  assert.deepEqual(targetFor('win32', 'x64'), {
    key: 'win32-x64',
    executable: 'weavatrix-git-mcp.exe'
  });
  assert.equal(targetFor('linux', 'x64').key, 'linux-x64');
  assert.equal(targetFor('linux', 'arm64').key, 'linux-arm64');
  assert.equal(targetFor('darwin', 'x64').key, 'darwin-x64');
  assert.equal(targetFor('darwin', 'arm64').key, 'darwin-arm64');
  assert.match(
    resolveBinary({ platform: 'darwin', arch: 'arm64' }),
    /vendor[\\/]darwin-arm64[\\/]weavatrix-git-mcp$/
  );
});

test('unsupported native targets fail closed', () => {
  assert.throws(() => targetFor('linux', 'ia32'), /unsupported platform/);
});

test('package contains only the native MCP distribution boundary', () => {
  assert.deepEqual(packageJson.files, [
    'npm/bin.js',
    'vendor',
    'server.json',
    'README.md',
    'BENCHMARKS.md',
    'LICENSE'
  ]);
  assert.deepEqual(packageJson.bin, {
    'weavatrix-git-mcp': 'npm/bin.js'
  });
  assert.equal(serverJson.packages[0].transport.type, 'stdio');
  assert.ok(serverJson.description.length <= 100);
});
