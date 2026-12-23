// Fails if a component uses a raw design value instead of a token.
import { readdirSync, readFileSync } from 'node:fs';

const ui = new URL('../ui/', import.meta.url);
const read = (name) => readFileSync(new URL(name, ui), 'utf8');
const RULES = [
  [/#[0-9a-f]{3,8}\b|\b(?:rgb|hsl|oklch)a?\(/i, 'colour'],
  [/(?<![\w.])(?!1px|2px|0)\d*\.?\d+(?:px|rem|em|pt)\b/, 'length'],
  [/border-radius:(?!\s*var\()/, 'corner'],
  [/font-size:(?!\s*(?:var\(|inherit))/, 'type size'],
  [/font-weight:(?!\s*var\()/, 'type weight'],
  [/font-family:(?!\s*var\()/, 'typeface'],
  [/(?:transition|animation):(?!\s*none)(?![^;]*var\()/, 'motion'],
  [/box-shadow:(?!\s*(?:var\(|none))/, 'shadow'],
];

const names = new Set([...read('tokens.css').matchAll(/(--[\w-]+):/g)].map((m) => m[1]));
const used = new Set();
const problems = [];
for (const file of readdirSync(ui).filter((f) => f.endsWith('.svelte') || f === 'base.css').sort()) {
  const text = read(file);
  for (const m of text.matchAll(/var\((--[\w-]+)/g)) used.add(m[1]);
  const start = file.endsWith('.svelte') ? text.indexOf('<style>') : 0;
  const markup = start < 0 ? text : text.slice(0, start);
  // Icons take their size from the tokens.
  for (const m of markup.matchAll(/<[A-Z]\w+[^>]*\b(size|strokeWidth)=/g)) problems.push(`${file}: icon with its own ${m[1]}`);
  if (start < 0) continue;
  const first = markup.split('\n').length;
  text.slice(start).split('\n').forEach((line, i) => {
    if (line.includes('@media')) return;
    for (const [pattern, what] of RULES) {
      if (pattern.test(line)) problems.push(`${file}:${first + i}: raw ${what}: ${line.trim().slice(0, 100)}`);
    }
  });
}
for (const t of used) if (!names.has(t)) problems.push(`unknown token ${t}`);
for (const t of names) if (!used.has(t)) problems.push(`unused token ${t}`);
if (problems.length) {
  console.error(problems.join('\n'));
  process.exit(1);
}
console.log(`design tokens: ${used.size} in use, no raw values`);
