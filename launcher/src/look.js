/** The look of the launcher: its style, and where its tabs are. Glass and the sidebar are the design of rosa-atra (recompdev/tequila#617). */
export const LOOKS = {
  style: { key: 'tequila.style', choices: [['default', 'Default'], ['glass', 'Glass']] },
  layout: { key: 'tequila.layout', choices: [['top', 'Top bar'], ['sidebar', 'Sidebar']] },
}

export const LOOK_DEFAULT = Object.freeze({ style: 'default', layout: 'top' })

/** Without a choice of the user, or with one that is not known, each is as it always was. */
export function lookOf(saved) {
  const pick = kind => (LOOKS[kind].choices.some(([value]) => value === saved?.[kind]) ? saved[kind] : LOOK_DEFAULT[kind])
  return { style: pick('style'), layout: pick('layout') }
}
