import type { LangTable } from '@/stores/gameLang'

/**
 * 可能是语言键的片段。
 *
 * 只有当片段确实能在语言表里查到才会被替换：`/Lotus/Types/...` 这类 uniqueName 和
 * `/Lotus/Interface/Icons/...` 这类贴图路径都查不到，会原样保留。
 */
const KEY_TOKEN = /\/[A-Za-z][A-Za-z0-9_.+-]*(?:\/[A-Za-z0-9_.+-]+)+/g

/** 整串查表；查不到就把里面内嵌的键挑出来逐个替换。 */
function resolveText(value: string, table: LangTable): string {
  const direct = table[value]
  if (direct !== undefined) return direct
  return value.replace(KEY_TOKEN, (token) => table[token] ?? token)
}

/** `|VAR|` 模板插值：模板是语言键，变量值本身也可能是语言键。 */
function interpolate(templateKey: string, vars: Record<string, string>, table: LangTable): string {
  return Object.entries(vars).reduce((text, [name, value]) => {
    const replacement = value.startsWith('/') ? resolveText(value, table) : value
    return text.split(`|${name}|`).join(replacement)
  }, table[templateKey] ?? templateKey)
}

/**
 * 把世界状态里的语言键换成当前游戏语言的文本。
 *
 * 1. 字符串整串是语言键就换成文本；否则把内嵌的键逐个替换 —— 节点名是
 *    `名称(星球)` 这样拼出来的，两段各是一个键。
 * 2. 字段旁边带 `<字段>Vars` 时，该字段是模板键，用 `|VAR|` 插值（对应后端的
 *    `embed_args`，插值参数由后端随负载给出）。
 *
 * 不是键的字符串原样返回，所以对还是中文的旧负载调用它也没有副作用。
 */
export function resolveWorldState<T>(value: T, table: LangTable): T {
  if (typeof value === 'string') return resolveText(value, table) as unknown as T
  if (Array.isArray(value)) {
    return value.map((item) => resolveWorldState(item, table)) as unknown as T
  }
  if (value !== null && typeof value === 'object') {
    const src = value as Record<string, unknown>
    const out: Record<string, unknown> = {}
    for (const [key, item] of Object.entries(src)) out[key] = resolveWorldState(item, table)

    for (const [key, vars] of Object.entries(src)) {
      if (!key.endsWith('Vars') || vars === null || typeof vars !== 'object') continue
      const field = key.slice(0, -'Vars'.length)
      const template = src[field]
      if (typeof template === 'string') {
        out[field] = interpolate(template, vars as Record<string, string>, table)
      }
    }
    return out as unknown as T
  }
  return value
}
