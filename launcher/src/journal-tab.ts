// Settings › Debug: the journal of a session, which the native engine writes (`native/crates/tequila-journal`).
//
// What is chosen here goes to the game as `TEQUILA_JOURNAL`, `_EVERY` and `_AREAS` (`src-tauri/src/journal.rs`, which has the same lists).

import { invoke } from '@tauri-apps/api/core'
import { icons, type LaunchOptions } from './controls'
import './journal-words'

interface Host {
  launch(): LaunchOptions
  save(label: string): void
  native(): boolean
  dataDir(): string
  size(bytes: number): string
}

// The number, the name, and what is said of it below: what it writes down, what it is good for, how to use it.
const LEVELS: [number, string, string[]][] = [
  [0, 'Off', []],
  [1, 'Overview', ['Totals for every area, and each long frame with its cause. For hours of play and for bug reports.']],
  [2, 'Frames', ['Also each frame: what the processor, the graphics card, RAM and SSD did in it, and where every thread stood when the game froze. For stutter.']],
  [3, 'Objects', ['Also single trees, objects, shadows, textures and buffers: what pops in and why, what is blurry, what fills the memory. For sessions of some minutes.']],
  [4, 'Everything', [
    'Also what each part of a frame costs the graphics card, and after each press of Insert a second of every single draw. For sessions of some minutes; it can cost some speed.',
    'Good for pop-in, stutter, blurry textures, full memory and a low frame rate. Press Insert right after you see it.',
  ]],
  [5, 'Lab', [
    'Only for experiments: it slows the game down on purpose. As before, and after each press of Insert some frames in which every single draw has the graphics card for itself, to see what it costs.',
    'Good for flicker, noisy shadows, wrong reflections, and finding out which draw costs the most. For pop-in and stutter, choose Everything.',
    'Stand still with the fault on the screen, press Insert and do not move for about 20 seconds: two whole frames are saved with their pictures. Each press takes up to 1 GB on the disk, and the game freezes for some seconds.',
  ]],
]

const EVERY: [string, string][] = [
  ['frame', 'Every frame'],
  ['10', '10 frames'],
  ['1s', '1 second'],
  ['5s', '5 seconds'],
]

const AREAS: [string, string][] = [
  ['picture', 'Picture'],
  ['vram', 'VRAM'],
  ['card', 'Graphics card'],
  ['processor', 'Processor'],
  ['ram', 'RAM'],
  ['ssd', 'SSD'],
  ['shaders', 'Shaders'],
  ['world', 'World'],
]

export function createJournalTab(host: Host) {
  const button = (cls: string, what: string, value: string | number, on: boolean, label: string, off = false) =>
    `<button type="button" class="${cls}" data-action="journal" data-journal="${what}" data-journal-value="${value}" aria-pressed="${on}"${off ? ' disabled' : ''}>${label}</button>`

  const row = (id: string, label: string, about: string[], control: string, dim = false) => `
    <div class="setting-row${dim ? ' is-dimmed' : ''}" id="journal-${id}">
      <div class="setting-info">
        <div class="setting-label-row"><span class="setting-label">${label}</span></div>
        ${about.map(text => `<p class="setting-desc">${text}</p>`).join('')}
      </div>
      <div class="setting-control-cell">${control}</div>
    </div>`

  // (Asked for each time the section is drawn, and shown when the answer is there.)
  let onDisk = ''
  async function look(): Promise<void> {
    const bytes = await invoke<number>('journals_size', { dataDir: host.dataDir() })
    const said = `On the disk now: ${host.size(bytes)}. The journals stay until you delete them.`
    if (said === onDisk) return
    onDisk = said
    const box = document.getElementById('journal-folder')?.querySelector('.setting-desc:last-child')
    if (box) box.textContent = said
  }

  function rows(): string {
    const { level, every, without } = host.launch().journal
    const native = host.native()
    const off = !native || level === 0
    const chosen = native ? (LEVELS.find(l => l[0] === level)?.[2] ?? []) : ['Only with the native engine.']
    // (Each text by itself, or it is not found in the other languages.)
    return [
      row(
        'level',
        'Level',
        ['Writes down what the game does while you play, with a summary in plain words. It counts from the next start.', ...chosen, ...(off ? [] : ['While you play, Insert marks a moment and takes a picture, so that it is easy to find afterwards.'])],
        `<div class="segmented" role="group" aria-label="Level">${LEVELS.map(([n, label]) => button('seg-btn', 'level', n, n === level, label, !native)).join('')}</div>`,
        !native,
      ),
      row(
        'every',
        'How Often',
        ['For numbers such as the memory in use. Things that happen are always written down.'],
        `<div class="segmented" role="group" aria-label="How Often">${EVERY.map(([word, label]) => button('seg-btn', 'every', word, word === every, label, off)).join('')}</div>`,
        off,
      ),
      row(
        'areas',
        'Areas',
        ['Frames, the camera, time, weather and your settings are in every journal.'],
        `<div class="journal-areas" role="group" aria-label="Areas">${AREAS.map(([word, label]) => button('filter-pill', 'area', word, !without.includes(word), label, off)).join('')}</div>`,
        off,
      ),
      row(
        'folder',
        'Journals',
        ['The .txt is for reading, the .tqj has everything. Neither has your name or your folders in it.', '“Report a problem” puts the journals of your last sessions into its zip, without the pictures.', onDisk],
        `<button type="button" class="btn sm" data-action="journal" data-journal="folder">${icons.folder}<span>Open Folder</span></button>`,
      ),
    ].join('')
  }

  function render(): string {
    void look().catch(() => undefined)
    return `
      <div class="adv-section">
        <h3 class="adv-section-title">Session Journal</h3>
        <div class="flat-rows" id="journal-rows">${rows()}</div>
      </div>`
  }

  /** A button of these rows was pressed. */
  async function press(pressed: HTMLElement | null | undefined): Promise<void> {
    const { journal: what, journalValue: value = '' } = pressed?.dataset ?? {}
    if (what === 'folder') return invoke<void>('open_journals', { dataDir: host.dataDir() })
    const { journal } = host.launch()
    if (what === 'level') journal.level = Number(value)
    else if (what === 'every') journal.every = value
    else if (what === 'area') journal.without = journal.without.includes(value) ? journal.without.filter(area => area !== value) : [...journal.without, value]
    else return
    host.save('Session journal')
    const box = document.getElementById('journal-rows')
    if (!box) return
    box.innerHTML = rows()
    box.querySelector<HTMLElement>(`[data-journal="${what}"][data-journal-value="${value}"]`)?.focus()
  }

  return { render, press }
}
