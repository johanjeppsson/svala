// Generates each client's copy of design/tokens.json. `--check` fails if a copy is stale.
// Plain Node, no dependencies.
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const tokens = JSON.parse(readFileSync(join(root, 'design/tokens.json'), 'utf8'));
const header = 'Generated from design/tokens.json by design/gen.mjs. Do not edit.';
const camel = (s) => s.replace(/-(.)/g, (_, c) => c.toUpperCase());

function css() {
  const lines = [`/* ${header} */`, ':root {'];
  for (const [k, v] of Object.entries(tokens.color)) lines.push(`  --${k}: ${v};`);
  for (const [k, v] of Object.entries(tokens.size)) lines.push(`  --${k}: ${v}px;`);
  for (const [k, v] of Object.entries(tokens.ratio)) lines.push(`  --ratio-${k}: ${v};`);
  for (const [k, v] of Object.entries(tokens.percent)) lines.push(`  --${k}: ${v}%;`);
  lines.push('}', '');
  return lines.join('\n');
}

function kotlin() {
  const lines = [
    `// ${header}`,
    'package app.svala.core',
    '',
    '/** Svala\'s shared look. Colors are ARGB, sizes are dp. */',
    'object Tokens {',
  ];
  for (const [k, v] of Object.entries(tokens.color)) {
    lines.push(`    const val ${camel(k)}: Long = 0xFF${v.slice(1).toUpperCase()}`);
  }
  for (const [k, v] of Object.entries(tokens.size)) lines.push(`    const val ${camel(k)}: Int = ${v}`);
  for (const [k, v] of Object.entries(tokens.ratio)) lines.push(`    const val ${camel(k)}Ratio: Float = ${v}f`);
  for (const [k, v] of Object.entries(tokens.percent)) lines.push(`    const val ${camel(k)}Percent: Int = ${v}`);
  lines.push('}', '');
  return lines.join('\n');
}

const outputs = {
  'web/src/tokens.css': css(),
  'android/core/src/main/kotlin/app/svala/core/Tokens.kt': kotlin(),
};
const check = process.argv.includes('--check');
let stale = false;
for (const [path, text] of Object.entries(outputs)) {
  const full = join(root, path);
  let old = null;
  try {
    old = readFileSync(full, 'utf8');
  } catch {}
  if (old === text) continue;
  if (check) {
    console.error(`${path} is out of date: run node design/gen.mjs`);
    stale = true;
  } else {
    writeFileSync(full, text);
    console.log(`wrote ${path}`);
  }
}
if (stale) process.exit(1);
