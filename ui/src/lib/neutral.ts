import type { LangTable } from '@/stores/gameLang'

/**
 * A text the game builds by interpolating a template.
 *
 * The export is language neutral: an effect line like `+15% 伤害` is published as
 * the language key of its template plus the values the game substituted into it.
 * The client resolves the template with the game language it selected and puts
 * the arguments back in.
 */
export interface Interpolated {
  /** language key of the template; empty when no template was found */
  template: string
  /** placeholder name -> value the game substituted */
  args?: Record<string, string>
  /**
   * The text as the export generated it. Only used when the selected language
   * has no entry for `template`, so a line never degrades to a bare key.
   */
  fallback?: string
}

/** Whether `value` is an interpolated text rather than a plain string. */
export function isInterpolated(value: unknown): value is Interpolated {
  return (
    typeof value === 'object' &&
    value !== null &&
    typeof (value as Interpolated).template === 'string'
  )
}

/**
 * Language keys embedded in a longer string.
 *
 * Only a fragment that is really in the language table is replaced, so a
 * uniqueName (`/Lotus/Types/...`) or a texture path survives untouched.
 */
const KEY_TOKEN = /\/[A-Za-z][A-Za-z0-9_.+-]*(?:\/[A-Za-z0-9_.+-]+)+/g

/** Resolve a string that is a language key, or holds embedded ones. */
export function resolveText(value: string, table: LangTable): string {
  const direct = table[value]
  if (direct !== undefined) return direct
  return value.replace(KEY_TOKEN, (token) => table[token] ?? token)
}

/** Substitute `|VAR|` placeholders of `template` with `args`. */
export function interpolate(
  template: string,
  args: Record<string, string> | undefined,
  table: LangTable,
): string {
  if (!args) return template
  return Object.entries(args).reduce((text, [name, value]) => {
    // an argument that is itself a language key is resolved too (a relic name
    // interpolates its era and category keys)
    const replacement = value.startsWith('/') ? resolveText(value, table) : value
    return text.split(`|${name}|`).join(replacement)
  }, template)
}

/**
 * Turn an interpolated (or plain) export value into display text.
 *
 * Falls back to the text the export was generated from when the table has no
 * entry for the template, and to the value itself when it is a plain string.
 */
export function resolveInterpolated(value: Interpolated | string, table: LangTable): string {
  if (typeof value === 'string') return resolveText(value, table)
  if (!value.template) return value.fallback ?? ''
  const template = resolveText(value.template, table)
  if (template === value.template && value.fallback) return value.fallback
  return interpolate(template, value.args, table)
}

/** Resolve a list of effect lines / paragraphs. */
export function resolveInterpolatedList(
  values: (Interpolated | string)[] | undefined,
  table: LangTable,
): string[] {
  return (values ?? []).map((value) => resolveInterpolated(value, table))
}

/** The text of an interpolated value, for searching rather than for display. */
export function neutralSearchText(value: Interpolated | string | undefined): string {
  if (value == null) return ''
  if (typeof value === 'string') return value
  const args = Object.values(value.args ?? {}).join(' ')
  return [value.fallback ?? '', value.template, args].filter(Boolean).join(' ')
}
