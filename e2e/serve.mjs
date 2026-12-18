// Builds a small library of generated pictures in a temporary folder and starts the app's
// server on it (`galeria.exe --server`). Never touches a real library or the user's config.
import { spawn } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname, resolve } from 'node:path';
import { deflateSync } from 'node:zlib';
import { fileURLToPath } from 'node:url';

const port = Number(process.argv[2] || 3797);
const here = dirname(fileURLToPath(import.meta.url));
const exe = process.env.GALERIA_EXE || resolve(here, '..', 'src-tauri', 'target', 'release', 'galeria.exe');
if (!existsSync(exe)) {
  console.error(`Not found: ${exe}. Run "cargo build --release" in src-tauri first.`);
  process.exit(1);
}

// --- a valid PNG of one colour, so thumbnails really get made
const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});
const crc32 = (buf) => {
  let c = 0xffffffff;
  for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
const chunk = (type, data) => {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
};
function png(w, h, [r, g, b]) {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr.set([8, 2, 0, 0, 0], 8); // 8-bit RGB
  const row = Buffer.concat([Buffer.from([0]), Buffer.from(Array.from({ length: w }, () => [r, g, b]).flat())]);
  const raw = Buffer.concat(Array.from({ length: h }, () => row));
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', ihdr), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
}

// --- the library: 4 in the timeline (one video), an event, a collection and a hidden one
export const FILES = {
  '2024/03 - Marzo/IMG_20240305_101010.png': [200, 60, 60],
  '2024/03 - Marzo/IMG_20240306_101010.png': [60, 160, 90],
  '2024/03 - Marzo/VID_20240307_101010.mp4': null,
  '2024/07 - Roma (Julio)/IMG_20240702_101010.png': [230, 170, 40],
  '2023/12 - Diciembre/IMG_20231224_200000.png': [40, 90, 200],
  'Favoritas/foto.png': [150, 60, 180],
  'Privadas/secreta.png': [90, 90, 90],
};

const base = join(tmpdir(), `galeria-e2e-${port}`);
rmSync(base, { recursive: true, force: true });
const root = join(base, 'Fotos');
for (const [rel, colour] of Object.entries(FILES)) {
  const full = join(root, ...rel.split('/'));
  mkdirSync(dirname(full), { recursive: true });
  writeFileSync(full, colour ? png(96, 64, colour) : Buffer.from('not a real video'));
}
const config = join(base, 'config.json');
writeFileSync(config, JSON.stringify({ libraryRoot: root, port, dataDir: join(base, 'data'), hiddenCategories: ['Privadas'], lanAccess: false }, null, 2));

const child = spawn(exe, ['--server'], { env: { ...process.env, GALERIA_CONFIG: config }, stdio: 'inherit' });
child.on('exit', (code) => process.exit(code ?? 0));
for (const sig of ['SIGINT', 'SIGTERM']) process.on(sig, () => child.kill());
