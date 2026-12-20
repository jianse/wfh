import http, { type BizResp, type CustomRequestConfig, type Page } from './index.ts'

export interface LangItem {
  unique_name: string
  value: string
}

/** 全文检索语言词条（按相关度排序，后端 page 从 0 开始） */
export async function search_langs(
  q: string,
  page: number,
  page_size: number,
  lang?: string,
): Promise<BizResp<Page<LangItem>>> {
  const { data } = await http.get<BizResp<Page<LangItem>>>(
    '/v1/public/raw_world_state/deps/langs/search',
    {
      params: { q, page, page_size, lang },
      skipAuth: true,
    } as CustomRequestConfig,
  )
  return data
}

/** 按语言键批量取词条；`lang` 缺省为 WeGame 中文。取不到的键返回 null。 */
export async function get_lang_items(
  names: string[],
  lang?: string,
): Promise<Record<string, string | null>> {
  const { data } = await http.get<BizResp<Record<string, string | null>>>(
    '/v1/public/raw_world_state/deps/lang',
    {
      params: { names: names.join(','), lang },
      skipAuth: true,
    } as CustomRequestConfig,
  )
  return data.data || {}
}
