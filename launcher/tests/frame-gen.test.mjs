import assert from 'node:assert/strict'
import { test } from 'node:test'
import { FG_MODES, expectedFrames, fgConflict, fgMaker, fgMakers, fgMode, makerChanges, modeChanges, mostFrames, OPTI_OUTPUTS, optiscalerMost, optiscalerNeeds, optiscalerOutput, optiscalerOutputBlock } from '../src/frame-gen.js'

const LAUNCH = { optiscalerXefg: false, optiscalerXefgMultiplier: 2, xemfgStandalone: false, useMfgUnlocker: true, dlssInt8: 'off' }
const at = (launch = {}, frameGeneration, generator, card = {}) =>
  ({ launch: { ...LAUNCH, ...launch }, frameGeneration, generator, nvidia: true, intel: false, dlss: 4, ...card })
const applied = (state, change) => ({
  ...state,
  launch: { ...state.launch, ...change.launch },
  frameGeneration: change.settings.frame_generation ?? state.frameGeneration,
  generator: change.settings.frame_generator ?? state.generator,
})

test('every saved config is in exactly one mode, as a start decides it', () => {
  for (const optiscalerXefg of [false, true]) {
    for (const useMfgUnlocker of [false, true]) {
      const mode = fgMode({ ...LAUNCH, optiscalerXefg, useMfgUnlocker })
      assert.equal(mode, optiscalerXefg ? 'optiscaler' : useMfgUnlocker ? 'mfg' : 'normal')
    }
  }
})

test('a mode sets only its two switches, from any mode to any other', () => {
  for (const from of FG_MODES) {
    for (const to of FG_MODES) {
      const launch = { ...LAUNCH, xemfgStandalone: true, optiscalerXefgMultiplier: 5, ...modeChanges(from) }
      const next = { ...launch, ...modeChanges(to) }
      assert.equal(fgMode(next), to)
      assert.ok(!(next.optiscalerXefg && next.useMfgUnlocker))
      assert.deepEqual([next.xemfgStandalone, next.optiscalerXefgMultiplier], [true, 5], 'kept for the way back')
    }
  }
})

test('Normal never makes frames with an add-on, whatever is still saved for the others', () => {
  const launch = { useMfgUnlocker: false, xemfgStandalone: true, optiscalerXefgMultiplier: 6 }
  for (const fg of [undefined, 'off', '2x', '4x']) {
    for (const gen of [undefined, 'dlss', 'fsr', 'xess']) {
      const now = expectedFrames(at(launch, fg, gen, { dlss: 2, unlocker: { times: 3, dynamic: false, target: null } }))
      assert.equal(now.owner, 'tequila')
      assert.ok(now.shows <= 2)
      assert.equal(fgConflict(at(launch, fg, gen)), undefined)
    }
  }
})

test('every offered maker is what the choice then shows, and nothing else is made', () => {
  for (const nvidia of [true, false]) {
    for (const mode of FG_MODES) {
      for (const fg of [undefined, '2x', '4x']) {
        for (const gen of [undefined, 'dlss', 'fsr', 'xess', 'anr']) {
          for (const xemfgStandalone of [false, true]) {
            for (const maker of fgMakers(mode, nvidia)) {
              const before = at({ ...modeChanges(mode), xemfgStandalone }, fg, gen, { nvidia, dlss: nvidia ? 4 : 0 })
              const change = makerChanges(maker, before)
              const after = applied(before, change)
              const name = JSON.stringify([nvidia, mode, fg, gen, xemfgStandalone, maker])
              assert.equal(fgMaker(after), maker, name)
              assert.equal(fgConflict(after), undefined, name)
              assert.equal(fgMode(after.launch), mode, name)
              if (before.frameGeneration === '4x' && after.frameGeneration !== 'default') assert.equal(after.frameGeneration, '4x', name)
            }
          }
        }
      }
    }
  }
})

test('two that would both make frames are told, and so is a generator the mode cannot use', () => {
  assert.equal(fgConflict(at({ xemfgStandalone: true }, '2x', 'fsr')), 'generator')
  assert.equal(fgMaker(at({ xemfgStandalone: true }, '2x', 'fsr')), 'fsr')
  assert.equal(fgConflict(at(modeChanges('optiscaler'), '2x', 'xess')), 'generator')
  assert.equal(fgConflict(at(modeChanges('optiscaler'), '2x', undefined, { nvidia: false })), 'twice')
  assert.equal(fgConflict(at(modeChanges('optiscaler'), '2x', 'dlss')), undefined)
})

test('the unlocker and OptiScaler say how many: 2x asked, 3x shown', () => {
  const unlocker = { times: 3, dynamic: false, target: 120 }
  const xemfg = expectedFrames(at({ xemfgStandalone: true }, '2x', 'dlss', { unlocker }))
  assert.deepEqual([xemfg.maker, xemfg.asked, xemfg.shows, xemfg.owner], ['xemfg', 2, 3, 'unlocker'])
  const dynamic = expectedFrames(at({ xemfgStandalone: true }, '2x', 'dlss', { unlocker: { ...unlocker, dynamic: true } }))
  assert.deepEqual([dynamic.shows, dynamic.target], [null, 120])
  const opti = expectedFrames(at({ ...modeChanges('optiscaler'), optiscalerXefgMultiplier: 3 }, '2x', 'dlss', { unlocker }))
  assert.deepEqual([opti.asked, opti.shows, opti.owner], [2, 3, 'optiscaler'])
  const six = (engine, streamline) => expectedFrames(at({ ...modeChanges('optiscaler'), optiscalerXefgMultiplier: 6, engine }, '4x', 'dlss', { streamline })).shows
  assert.deepEqual([six('native', true), six('classic', true), six('native')], [6, 6, 6], 'both engines go through Streamline')
  assert.equal(six('native', false), 4, "without it the game's own setting counts")
  const back = makerChanges('optiscaler', at({ ...modeChanges('optiscaler'), optiscalerXefgMultiplier: 3 }, 'off', 'dlss'))
  assert.equal(back.settings.frame_generation, '3x', 'on again with the number chosen before')
})

test('ANR makes up to 6x in Normal mode, with Native only', () => {
  const normal = { useMfgUnlocker: false }
  const six = expectedFrames(at({ ...normal, engine: 'native' }, '6x', 'anr', { nvidia: false, dlss: 0 }))
  assert.deepEqual([six.maker, six.shows, six.most, six.owner], ['anr', 6, 6, 'tequila'])
  assert.equal(fgMaker(at({ ...normal, engine: 'classic' }, '2x', 'anr')), 'auto')
  assert.equal(fgConflict(at({ engine: 'native' }, '2x', 'anr')), 'generator')
  assert.equal(makerChanges('dlss', at({ engine: 'native' }, '2x', 'anr')).settings.frame_generator, 'dlss')
  for (const generator of ['dlss', 'fsr', 'xess']) assert.ok(expectedFrames(at(normal, '6x', generator)).shows <= 4)
})

test('no method is said to make more than it can', () => {
  const card = { nvidia: true, intel: false, dlss: 2 }
  assert.deepEqual(['off', 'auto', 'dlss', 'fsr', 'xess'].map(m => mostFrames(m, card)), [0, 2, 2, 2, 2])
  assert.equal(mostFrames('xess', { ...card, intel: true }), 4)
  assert.deepEqual([mostFrames('dlss', { ...card, dlss: 0 }), mostFrames('auto', { ...card, dlss: 0 })], [0, 2])
  assert.equal(mostFrames('auto', { nvidia: false, intel: false, dlss: 0 }), 2)
  const held = expectedFrames(at({ useMfgUnlocker: false }, '4x', 'dlss', { dlss: 2 }))
  assert.deepEqual([held.asked, held.shows], [4, 2], 'the saved 4x stays and is told as 2x')
})

test("the unlocker's own count for DLSS is what is expected, where it goes before the game's", () => {
  const of = unlocker => expectedFrames({
    launch: { optiscalerXefg: false, optiscalerXefgMultiplier: 2, xemfgStandalone: false, useMfgUnlocker: true, dlssInt8: 'off' },
    frameGeneration: '3x', generator: 'dlss', nvidia: true, intel: false, dlss: 4, unlocker: { times: null, dynamic: false, target: null, ...unlocker },
  })
  assert.deepEqual([of({}).shows, of({}).owner], [3, 'tequila'])
  assert.deepEqual([of({ dlssDynamic: true, dlssTarget: 120 }).shows, of({ dlssDynamic: true, dlssTarget: 120 }).target], [null, 120])
  assert.deepEqual([of({ dlssFixed: 6 }).shows, of({ dlssFixed: 6 }).owner], [6, 'unlocker'])
  // Less than asked for follows the game again with the next start.
  assert.equal(of({ dlssFixed: 2 }).shows, 3)
})

const RTX50 = { nvidia: true, gpu: 'NVIDIA GeForce RTX 5070', f5: false }
const RTX40 = { nvidia: true, gpu: 'NVIDIA GeForce RTX 4060', f5: false }
const RTX30 = { nvidia: true, gpu: 'NVIDIA GeForce RTX 3060 Ti', f5: false }
const RADEON = { nvidia: false, gpu: 'AMD Radeon RX 9070', f5: false }

test('OptiScaler offers only what works on the card, and a start takes XeSS for the rest', () => {
  const offered = card => OPTI_OUTPUTS.filter(output => !optiscalerOutputBlock(output, card))
  assert.deepEqual(offered(RTX50), ['xess', 'dlss', 'fsr'])
  assert.deepEqual(offered(RTX40), ['xess', 'dlss', 'fsr'])
  assert.deepEqual(offered({ ...RTX40, f5: true }), ['xess', 'xefg', 'dlss', 'fsr'], 'OptiScaler-F5 alone takes Streamline')
  assert.deepEqual(offered(RTX30), ['xess', 'fsr'])
  assert.deepEqual(offered(RADEON), ['xess'])
  for (const card of [RTX50, RTX40, RTX30, RADEON]) {
    for (const output of OPTI_OUTPUTS) assert.equal(optiscalerOutput(output, card), offered(card).includes(output) ? output : 'xess')
    for (const other of [undefined, '', 'nukems']) assert.equal(optiscalerOutput(other, card), 'xess')
  }
})

test('each OptiScaler output goes as far as it can, and its runtimes are its own', () => {
  const most = (output, card, streamline = true) => optiscalerMost({ ...card, output, streamline })
  assert.deepEqual(OPTI_OUTPUTS.map(output => most(output, RTX50)), [6, 6, 6, 2])
  assert.deepEqual(OPTI_OUTPUTS.map(output => most(output, RTX40)), [6, 6, 2, 2])
  assert.deepEqual([most('xess', RTX50, false), most('fsr', RTX50, false)], [4, 2])
  const shows = (output, times) => expectedFrames(at({ ...modeChanges('optiscaler'), optiscalerXefgMultiplier: times }, '4x', 'dlss', { ...RTX40, output, streamline: true })).shows
  assert.deepEqual([2, 4, 6].map(times => OPTI_OUTPUTS.map(output => shows(output, times))), [[2, 2, 2, 2], [4, 4, 2, 2], [6, 6, 2, 2]])
  const needs = (output, f5, rtx50 = false, nvidia = true) => optiscalerNeeds(output, { nvidia, f5, rtx50 })
  assert.deepEqual(needs('xess', false), ['optiscaler', 'dlssg-to-xefg', 'xess'])
  assert.deepEqual(needs('xess', false, false, false), ['optiscaler', 'dlssg-to-xefg', 'xess', 'streamline'])
  assert.deepEqual(needs('xefg', true), ['optiscaler-f5', 'dlss-nr-compat', 'xess', 'streamline'])
  assert.deepEqual(needs('dlss', true, true), ['optiscaler-f5', 'dlss-nr', 'streamline'])
  assert.deepEqual(needs('fsr', false), ['optiscaler', 'fsr'])
})

test('DLSS by itself goes to 6x where the card has it', () => {
  const normal = { useMfgUnlocker: false, engine: 'native' }
  const six = expectedFrames(at(normal, '6x', 'dlss', { dlss: 6 }))
  assert.deepEqual([six.shows, six.most, six.owner], [6, 6, 'tequila'])
  assert.equal(expectedFrames(at(normal, '6x', undefined, { dlss: 6 })).shows, 6, 'Auto is DLSS')
  assert.equal(expectedFrames(at(normal, '6x', 'dlss', { dlss: 4 })).shows, 4)
})
