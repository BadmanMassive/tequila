export interface Look {
  style: string
  layout: string
}
export const LOOKS: Record<keyof Look, { key: string; choices: [string, string][] }>
export const LOOK_DEFAULT: Readonly<Look>
export function lookOf(saved: Partial<Record<keyof Look, string | null>> | null | undefined): Look
