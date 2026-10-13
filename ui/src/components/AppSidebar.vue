<script setup lang="ts">
import { computed } from 'vue'
import { useAuthStore } from '@/stores/auth'
import { useGameLangStore } from '@/stores/gameLang'
import { useThemeStore } from '@/stores/theme'
import { switchGameLang } from '@/lib/gameLang'
import { wfhName } from '@/router/wfh'
import { fmt } from '@/lib/utils'
import { useOCounts, type StoreName } from '@/util/localDB'

const auth = useAuthStore()
const gameLang = useGameLangStore()
const theme = useThemeStore()

const counts = useOCounts()

/**
 * Switch the game language from the drawer.
 *
 * On failure the `<select>` is put back to the language that is actually in use,
 * so it never claims a language that is not being displayed.
 */
async function onLangChange(e: Event) {
  const el = e.target as HTMLSelectElement
  const previous = gameLang.current
  if (el.value === previous) return
  if (!(await switchGameLang(el.value))) el.value = previous
}

interface DbNavItem {
  view: string
  label: string
  icon: string
  /** 对应的本地数据库分类；不设置则不显示数量 */
  store?: StoreName
}

const DB_NAV: DbNavItem[] = [
  {
    view: 'warframes',
    label: '战甲',
    store: 'Warframes',
    icon: '<path d="M12 3a4 4 0 0 0-4 4v2H6a2 2 0 0 0-2 2v2a2 2 0 0 0 2 2h1v4h10v-4h1a2 2 0 0 0 2-2v-2a2 2 0 0 0-2-2h-2V7a4 4 0 0 0-4-4z"/>',
  },
  {
    view: 'weapons',
    label: '武器',
    store: 'Weapons',
    icon: '<path d="M4 20L16 8l-4-4L4 12zM16 8l4 4"/>',
  },
  {
    view: 'mods',
    label: '振幅晶体',
    store: 'Upgrades',
    icon: '<rect x="3" y="3" width="18" height="18" rx="3"/><path d="M3 9h18M9 9v12"/>',
  },
  {
    view: 'arcane',
    label: '赋能',
    store: 'Arcane',
    icon: '<circle cx="12" cy="12" r="8"/><path d="M12 8l2 4-2 4-2-4z"/>',
  },
  {
    view: 'relics',
    label: '遗物',
    store: 'Relics',
    icon: '<path d="M12 3l8 5-8 5-8-5z"/><path d="M4 12l8 5 8-5M4 16l8 5 8-5"/>',
  },
  {
    view: 'relic-lookup',
    label: '遗物检索',
    icon: '<circle cx="11" cy="11" r="7"/><path d="M20 20l-3.5-3.5"/><path d="M11 8v6M8 11h6"/>',
  },
  {
    view: 'resources',
    label: '资源',
    store: 'Resources',
    icon: '<path d="M12 3l7 4v5c0 5-3.5 8-7 9-3.5-1-7-4-7-9V7z"/>',
  },
  {
    view: 'recipes',
    label: '配方',
    store: 'Recipes',
    icon: '<path d="M4 7h16M7 7v12h10V7M9 7V4h6v3"/>',
  },
]

const dbItems = computed(() =>
  DB_NAV.map((item) => ({
    view: item.view,
    label: item.label,
    icon: item.icon,
    count: item.store ? fmt(counts.value[item.store]) : '',
  })),
)

const systemItems = [
  {
    view: 'world-state',
    label: '事件追踪',
    icon: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a15 15 0 0 1 0 18M12 3a15 15 0 0 0 0 18"/>',
  },
  {
    view: 'about',
    label: '关于',
    icon: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8h.01"/>',
  },
  {
    view: 'sync-status',
    label: '数据同步',
    icon: '<ellipse cx="12" cy="6" rx="7" ry="3"/><path d="M5 6v6c0 1.66 3.13 3 7 3s7-1.34 7-3V6"/><path d="M5 12v6c0 1.66 3.13 3 7 3s7-1.34 7-3v-6"/>',
  },
]

const adminItems = computed(() => {
  const items = []
  if (auth.canMaintain) {
    items.push(
      {
        view: 'sync-records',
        label: '同步记录',
        icon: '<path d="M4 12a8 8 0 0 1 13.7-5.7L20 8"/><path d="M20 4v4h-4"/><path d="M20 12a8 8 0 0 1-13.7 5.7L4 16"/><path d="M4 20v-4h4"/>',
      },
      {
        view: 'rewrite',
        label: '重写数据',
        icon: '<path d="M4 7h9M19 7h1M4 17h1M11 17h9"/><circle cx="16" cy="7" r="2.2"/><circle cx="8" cy="17" r="2.2"/>',
      },
    )
  }
  if (auth.canAdmin) {
    items.push(
      {
        view: 'users',
        label: '用户管理',
        icon: '<circle cx="9" cy="8" r="3"/><path d="M3 20a6 6 0 0 1 12 0"/><path d="M16 5.5a3 3 0 0 1 0 5.8M18.5 20a6 6 0 0 0-3-5.2"/>',
      },
      {
        view: 'languages',
        label: '语言管理',
        icon: '<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3a15 15 0 0 1 0 18M12 3a15 15 0 0 0 0 18"/>',
      },
      {
        view: 'wire',
        label: '语言映射',
        icon: '<path d="M10 13a5 5 0 0 0 7.5.5l2-2a5 5 0 0 0-7-7l-1.5 1.5"/><path d="M14 11a5 5 0 0 0-7.5-.5l-2 2a5 5 0 0 0 7 7l1.5-1.5"/>',
      },
    )
  }
  return items
})
</script>

<template>
  <aside class="sidebar" data-od-id="sidebar">
    <div class="sidebar-brand">
      <span class="brand-mark">仓</span>
      <div>
        <div class="brand-name">仓鼠助手</div>
        <div class="brand-sub">Warframe 数据百科</div>
      </div>
    </div>

    <nav class="nav" id="nav">
      <RouterLink
        class="nav-item"
        :to="{ name: 'wfh-home' }"
        active-class="active"
        exact-active-class="active"
      >
        <span class="ni"
          ><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6">
            <path d="M3 11l9-7 9 7" />
            <path d="M5 10v10h14V10" /></svg
        ></span>
        <span>主页</span>
      </RouterLink>

      <div class="nav-label">数据库</div>
      <RouterLink
        v-for="item in dbItems"
        :key="item.view"
        class="nav-item"
        :to="{ name: wfhName(item.view) }"
        active-class="active"
      >
        <span class="ni"
          ><svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            v-html="item.icon"
        /></span>
        <span>{{ item.label }}</span>
        <span class="count">{{ item.count }}</span>
      </RouterLink>

      <div class="nav-label">世界状态</div>
      <RouterLink class="nav-item" :to="{ name: 'wfh-world-state' }" active-class="active">
        <span class="ni"
          ><svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            v-html="systemItems[0].icon"
        /></span>
        <span>事件追踪</span>
      </RouterLink>

      <div class="nav-label">系统</div>
      <RouterLink
        v-for="item in systemItems.slice(1)"
        :key="item.view"
        class="nav-item"
        :to="{ name: wfhName(item.view) }"
        active-class="active"
      >
        <span class="ni"
          ><svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            v-html="item.icon"
        /></span>
        <span>{{ item.label }}</span>
      </RouterLink>

      <template v-if="adminItems.length">
        <div class="nav-label nav-gate">管理后台</div>
        <RouterLink
          v-for="item in adminItems"
          :key="item.view"
          class="nav-item nav-gate"
          :to="{ name: wfhName(item.view) }"
          active-class="active"
        >
          <span class="ni"
            ><svg
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="1.6"
              v-html="item.icon"
          /></span>
          <span>{{ item.label }}</span>
        </RouterLink>
      </template>
    </nav>

    <div class="sidebar-foot">
      <!-- On narrow screens the theme and game language controls live here
           instead of the topbar, which keeps the bar to navigation and search. -->
      <div class="side-settings">
        <button
          class="side-ctl"
          id="drawer-theme-toggle"
          type="button"
          :aria-pressed="theme.isDark ? 'true' : 'false'"
          :aria-label="theme.isDark ? '切换到浅色模式' : '切换到深色模式'"
          :title="theme.isDark ? '切换到浅色模式' : '切换到深色模式'"
          data-od-id="drawer-theme-toggle"
          @click="theme.toggle()"
        >
          <svg v-if="theme.isDark" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20.5 14.3A8.5 8.5 0 1 1 9.7 3.5a6.8 6.8 0 0 0 10.8 10.8z" /></svg>
          <svg v-else viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="4.2" /><path d="M12 2.6v2.2M12 19.2v2.2M2.6 12h2.2M19.2 12h2.2M5.3 5.3l1.6 1.6M17.1 17.1l1.6 1.6M18.7 5.3l-1.6 1.6M6.9 17.1l-1.6 1.6" /></svg>
          <span>{{ theme.isDark ? '深色模式' : '浅色模式' }}</span>
        </button>

        <label
          class="side-ctl side-lang"
          title="游戏语言：切换战甲、武器、Mod、遗物等名称与描述的语言"
        >
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="9" /><path d="M3 12h18" /><path d="M12 3c2.6 3 2.6 15 0 18M12 3c-2.6 3-2.6 15 0 18" /></svg>
          <select
            class="side-select"
            id="drawer-lang-select"
            aria-label="游戏语言"
            :value="gameLang.current"
            :disabled="gameLang.loading"
            :aria-busy="gameLang.loading ? 'true' : 'false'"
            data-od-id="drawer-lang-select"
            @change="onLangChange"
          >
            <option v-for="o in gameLang.options" :key="o.id" :value="o.id" :disabled="!o.available">
              {{ o.label }}{{ o.available ? '' : '（未生成）' }}
            </option>
          </select>
        </label>
      </div>

      <div class="sync-line"><span class="status-dot"></span> 数据已同步</div>
      <div class="meta">版本 2026.09 · 官方导出</div>
    </div>
  </aside>
</template>
