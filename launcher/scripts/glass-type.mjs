#!/usr/bin/env node
// Writes src/glass-type.css: the text sizes of the Glass style, from those of the other style sheets.
// The steps are those of recompdev/tequila#617 (rosa-atra): nothing below 12 px, and small text 1 to 1.5 px larger.
// Run it again after text sizes were added or changed: npm run style:glass

import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const SRC = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../src')
const FILES = ['style.css', 'shell.css', 'tequila-ui.css', 'mods/mods.css', 'marketplace/marketplace.css', 'trophies/trophies.css', 'picker/picker.css', 'release-notes.css', 'debug-tab.css']
const STEPS = { 11: 12.5, 11.5: 12.5, 12: 13, 12.5: 13.5, 13: 14, 13.5: 14 }
// Sizes that go with the window get one of their own in glass.css.
const larger = px => STEPS[px] ?? (px < 11 ? 12 : px)

/** Every rule outside @media and @keyframes, as [selector, body]. */
function* rules(css) {
  css = css.replace(/\/\*[\s\S]*?\*\//g, '')
  let at = 0
  while (at < css.length) {
    const open = css.indexOf('{', at)
    if (open < 0) return
    const head = css.slice(at, open).split(';').pop().trim()
    let end = open + 1
    for (let depth = 1; depth; end++) depth += { '{': 1, '}': -1 }[css[end]] ?? 0
    if (!head.startsWith('@')) yield [head.replace(/\s+/g, ' '), css.slice(open + 1, end - 1)]
    at = end
  }
}

/** The size that a rule sets, whatever it is: a later one has to win over an earlier one here too. */
function sizeOf(body) {
  let size
  for (const [, name, value] of body.matchAll(/(?:^|[;\s])(font|font-size)\s*:\s*([^;]+)/g)) {
    if (name === 'font-size' || /^(inherit|var\([^)]*\))$/.test(value.trim())) size = name === 'font' && value.trim() !== 'inherit' ? undefined : value.trim()
    else size = /((?:clamp|min|max|calc)\((?:[^()]|\([^()]*\))*\)|var\([^)]*\)|[\d.]+(?:px|em|rem|%))(?=\/|\s)/.exec(value)?.[1]
  }
  return size?.replace(/\s+/g, ' ').replace(/^([\d.]+)px$/, (_, px) => `${larger(Number(px))}px`)
}

const out = ['/* Made by scripts/glass-type.mjs: the text sizes of the Glass style. */', '']
for (const file of FILES) {
  const found = [...rules(fs.readFileSync(path.join(SRC, file), 'utf8').replaceAll('\r\n', '\n'))]
    .map(([selector, body]) => [selector, sizeOf(body)])
    .filter(([selector, size]) => size && !/^(:root|html|from|to|\d)/.test(selector) && !size.startsWith('clamp('))
  if (!found.length) continue
  out.push(`/* ${file} */`, ':where(:root[data-style="glass"]) {')
  for (const [selector, size] of found) out.push(`  ${selector} { font-size: ${size}; }`)
  out.push('}', '')
}
fs.writeFileSync(path.join(SRC, 'glass-type.css'), out.join('\n'), 'utf8')
