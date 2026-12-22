#!/usr/bin/env node
// Makes the update signing key of Hivo Threads, once. The secret half goes straight into the repository's
// Actions secret UPDATE_SIGNING_KEY through `gh` (standard input) and is never printed or written to a file.
// The public half is printed: it belongs in desktop/update-key.pub.
//
//   node tools/new-update-key.mjs            (needs `gh` signed in with access to the repository)
//
// A new key cuts off the installed apps: they trust only the key they were built with. So an existing
// secret is left alone unless --replace is given.
import { spawnSync } from 'node:child_process';
import { generateKeyPairSync, randomBytes } from 'node:crypto';

const REPO = 'chvdbhcx-del/hivo-threads';
const NAME = 'UPDATE_SIGNING_KEY';
const gh = (args, input) => spawnSync('gh', args, { input, encoding: 'utf8' });
const fail = (msg) => { console.error(msg); process.exit(1); };

const list = gh(['secret', 'list', '--repo', REPO]);
if (list.status !== 0) fail(`gh cannot read the secrets of ${REPO}: ${list.stderr || list.error}`);
if (new RegExp(`^${NAME}\\s`, 'm').test(list.stdout) && !process.argv.includes('--replace')) {
  fail(`${NAME} already exists in ${REPO}: nothing changed`);
}

const { privateKey, publicKey } = generateKeyPairSync('ed25519');
const seed = privateKey.export({ format: 'der', type: 'pkcs8' }).subarray(-32);
const pub = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32);
const id = randomBytes(8);
const secret = Buffer.concat([seed, pub]);
// minisign's unencrypted secret key: algorithms, empty salt and limits, id, key, empty checksum (tools/minisign.mjs does not use it)
const raw = Buffer.concat([Buffer.from('Ed'), Buffer.from([0, 0]), Buffer.from('B2'), Buffer.alloc(48), id, secret, Buffer.alloc(32)]);

const set = gh(['secret', 'set', NAME, '--repo', REPO], raw.toString('base64'));
if (set.status !== 0) fail(`the secret was not saved: ${set.stderr || set.error}`);
console.log(`${NAME} is saved in ${REPO}. Public key for desktop/update-key.pub:`);
console.log(Buffer.concat([Buffer.from('Ed'), id, pub]).toString('base64'));
