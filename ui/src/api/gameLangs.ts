import http, { type BizResp, type CustomRequestConfig } from './index.ts'

/**
 * A selectable game data language.
 *
 * Warframe ships three distinct language tables: the WeGame (Tencent) Chinese
 * client, and the international (Steam / Digital Extremes) client in Chinese
 * and in English. They are different tables, not just different locales, so the
 * game language is picked independently of the UI language.
 */
export interface GameLangInfo {
  /** stable id, e.g. `intl_en` */
  id: string
  /** human readable label, e.g. `国际服英文` */
  label: string
  /** whether the backend has generated this table */
  available: boolean
  /** number of entries in the table, `0` when unavailable */
  entries: number
  /** file name below the locale base, e.g. `lang.intl_en.json` */
  file: string
}

/** List the game languages the backend can serve. Public, no auth needed. */
export async function list_game_langs(): Promise<GameLangInfo[]> {
  const { data } = await http.get<BizResp<GameLangInfo[]>>(
    '/v1/public/raw_world_state/deps/game_langs',
    { skipAuth: true } as CustomRequestConfig,
  )
  return data.data || []
}

/**
 * Regenerate every game language table from its game CDN (admin only).
 *
 * Returns the entry count per language; a language whose CDN fetch failed is
 * logged by the backend and simply absent from the result.
 */
export async function generate_all_game_langs(): Promise<Record<string, number>> {
  const { data } = await http.post<BizResp<Record<string, number>>>(
    '/v1/authed/raw_world_state/deps/langs/generate_all',
    null,
    { timeout: 300000 },
  )
  return data.data || {}
}
