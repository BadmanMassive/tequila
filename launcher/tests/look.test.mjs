import assert from 'node:assert/strict'
import fs from 'node:fs'
import { test } from 'node:test'
import { LOOK_DEFAULT, LOOKS, lookOf } from '../src/look.js'

const read = name => fs.readFileSync(new URL(`../src/${name}`, import.meta.url), 'utf8').replaceAll('\r\n', '\n')
const RAIL = 196

test('the launcher looks as it always did until something else is picked', () => {
  assert.deepEqual({ ...LOOK_DEFAULT }, { style: 'default', layout: 'top' })
  for (const saved of [null, undefined, {}, { style: null, layout: null }, { style: 'Glass', layout: 'left' }]) {
    assert.deepEqual(lookOf(saved), { ...LOOK_DEFAULT })
  }
})

test('style and layout are picked one by one, and each stays', () => {
  assert.deepEqual(LOOKS.style.choices.map(([value]) => value), ['default', 'glass'])
  assert.deepEqual(LOOKS.layout.choices.map(([value]) => value), ['top', 'sidebar'])
  for (const [style] of LOOKS.style.choices) {
    for (const [layout] of LOOKS.layout.choices) assert.deepEqual(lookOf({ style, layout }), { style, layout })
  }
  assert.deepEqual(lookOf({ style: 'glass', layout: 'left' }), { style: 'glass', layout: 'top' })
  assert.notEqual(LOOKS.style.key, LOOKS.layout.key)
})

/** The rules inside `@media (max-width: …)`, as one text without the spaces. */
function narrow(css) {
  const found = new Map()
  for (const media of css.matchAll(/@media \(max-width: (\d+)px\) \{/g)) {
    let at = media.index + media[0].length
    const from = at
    for (let depth = 1; depth; at++) depth += { '{': 1, '}': -1 }[css[at]] ?? 0
    const rules = css.slice(from, at - 1).replace(/\s+/g, ' ').trim()
    const width = Number(media[1])
    found.set(width, [found.get(width), rules].filter(Boolean).join(' '))
  }
  return found
}

test('the rules for narrow windows come sooner by the width of the sidebar', () => {
  const page = narrow(['tequila-ui.css', 'trophies/trophies.css', 'debug-tab.css'].map(read).join('\n'))
  // That one is about the buttons in the header, which is as wide as the window.
  page.delete(1280)
  const sidebar = narrow(read('sidebar.css'))
  assert.deepEqual([...sidebar.keys()].sort(), [...page.keys()].map(width => width + RAIL).sort())
  for (const [width, rules] of page) {
    assert.equal(sidebar.get(width + RAIL), `:where(:root[data-layout="sidebar"]) { ${rules} }`, `${width} px`)
  }
  assert.ok(read('sidebar.css').includes(`--teq-rail-w: ${RAIL}px;`))
})

test('no rule of the sidebar touches the top bar', () => {
  const css = read('sidebar.css').replace(/\/\*[\s\S]*?\*\//g, '').replace(/@media[^{]*\{\s*:where\(:root\[data-layout="sidebar"\]\) \{[\s\S]*?\n {2}\}\n\}/g, '')
  const selectors = [...css.matchAll(/([^{}]+)\{/g)].map(found => found[1].trim()).filter(found => !found.startsWith('@media'))
  assert.ok(selectors.length > 20)
  for (const selector of selectors) {
    for (const part of selector.split(/,\s*(?![^(]*\))/)) {
      assert.match(part, /\[data-layout="sidebar"\]|\.teq-rail|\.rail-(footer|update-row)/)
    }
  }
})

test('no rule of Glass touches the default style, and no text of Glass is below 12 px', () => {
  const own = read('glass.css').replace(/\/\*[\s\S]*?\*\//g, '')
  for (const [, selector] of own.matchAll(/([^{}]+)\{/g)) assert.match(selector.trim(), /^:root\[data-style="glass"\]/)
  const type = read('glass-type.css').replace(/\/\*[\s\S]*?\*\//g, '')
  const depth0 = type.replace(/\{(?:[^{}]|\{[^{}]*\})*\}/g, '').split('\n').map(line => line.trim()).filter(Boolean)
  assert.ok(depth0.length >= 5)
  for (const selector of depth0) assert.equal(selector, ':where(:root[data-style="glass"])')
  for (const [, size] of type.matchAll(/font-size: ([\d.]+)px/g)) assert.ok(Number(size) >= 12, size)
})

test('the sidebar moves every button of the top bar and makes none anew', () => {
  const main = read('main.ts')
  const apply = main.slice(main.indexOf('function applyLayout('), main.indexOf('function renderLookControl('))
  for (const part of ['top-tabs', 'top-report-btn', 'rail-notes-btn', 'rail-update-btn', 'ver-menu']) {
    assert.ok(apply.includes(part), part)
  }
  assert.ok(!/innerHTML|cloneNode/.test(apply))
})
