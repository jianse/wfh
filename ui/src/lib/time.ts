import { useIntervalFn, useTimestamp } from '@vueuse/core'

/**
 * 每秒更新一次的当前时间戳。
 *
 * `@vueuse/core` v15 的 `useTimestamp` 不再接受 `interval` 选项，改用
 * `scheduler` 回调（返回一个 Pausable）。
 */
export function useSecondTimestamp() {
  return useTimestamp({ scheduler: (cb) => useIntervalFn(cb, 1000) })
}
