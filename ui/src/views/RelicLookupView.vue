<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import RelicCard from '@/components/RelicCard.vue'
import { isDefaultRelicRefine, useORelics, useORecipes, useOWarframes, useOWeapons, type Recipe } from '@/util/localDB'
import { useTransStore } from '@/stores/translations'
import { lastSegment, partKey, RELIC_IMG_BASE, useRelicRows, type RelicRow } from '@/lib/relic'

const relics = useORelics()
const warframes = useOWarframes()
const weapons = useOWeapons()
const recipes = useORecipes()
const { wf_t } = useTransStore()

const relicRows = useRelicRows(relics)

/**
 * 参与匹配的遗物。
 *
 * 同一件遗物的优良/无暇/光辉条目与普通条目奖励相同，只保留普通那一份，否则每件
 * 遗物都会列出四遍。
 */
const matchableRelics = computed(() => relicRows.value.filter((r) => isDefaultRelicRefine(r.refine)))

type Kind = 'part' | 'warframe' | 'weapon'

interface PickerItem {
  /** 唯一键：部件的奖励 uniqueName，或战甲 / 武器的 uniqueName */
  key: string
  kind: Kind
  name: string
  img?: string
}

const KIND_LABEL: Record<Kind, string> = { part: '部件', warframe: '战甲', weapon: '武器' }

const imgFor = (textureLocation?: string) =>
  textureLocation ? RELIC_IMG_BASE + textureLocation : undefined

/** 所有遗物奖励部件（按 uniqueName 去重）。 */
const rewardItems = computed<PickerItem[]>(() => {
  const map = new Map<string, PickerItem>()
  for (const r of relics.value) {
    for (const rw of r.relicRewards || []) {
      if (!rw.uniqueName || map.has(rw.uniqueName)) continue
      map.set(rw.uniqueName, {
        key: rw.uniqueName,
        kind: 'part',
        name: wf_t(rw.uniqueName, 'name') || rw.name || lastSegment(rw.uniqueName),
        img: imgFor(rw.textureLocation),
      })
    }
  }
  return [...map.values()]
})

/** 可作为“整体”选择的 Prime 战甲与武器。 */
const buildableItems = computed<PickerItem[]>(() => {
  const isPrime = (key: string, name: string) => /prime/i.test(name) || /prime/i.test(key)
  const out: PickerItem[] = []
  for (const w of warframes.value) {
    const name = wf_t(w.uniqueName, 'name') || w.name
    if (!isPrime(w.uniqueName, name)) continue
    out.push({ key: w.uniqueName, kind: 'warframe', name, img: imgFor(w.textureLocation) })
  }
  for (const w of weapons.value) {
    const name = wf_t(w.uniqueName, 'name') || w.name
    if (!isPrime(w.uniqueName, name)) continue
    out.push({ key: w.uniqueName, kind: 'weapon', name, img: imgFor(w.textureLocation) })
  }
  return out
})

const index = computed<PickerItem[]>(() => [...rewardItems.value, ...buildableItems.value])

const recipeByResult = computed(() => {
  const map = new Map<string, Recipe>()
  for (const r of recipes.value) {
    if (!map.has(r.resultType)) map.set(r.resultType, r)
  }
  return map
})

/** 计算某个“整体”物品对应的部件 key 集合（用于匹配遗物奖励）。 */
function partKeysFor(item: PickerItem): Set<string> {
  const keys = new Set<string>()
  const recipe = item.kind === 'part' ? undefined : recipeByResult.value.get(item.key)
  if (recipe) {
    keys.add(partKey(recipe.uniqueName))
    for (const ing of recipe.ingredients) keys.add(partKey(ing.ItemType))
    return keys
  }
  // 回退：按名称前缀粗略匹配
  const base = lastSegment(item.key)
  for (const r of rewardItems.value) {
    const seg = lastSegment(r.key)
    if (seg.startsWith(base) || base.startsWith(seg)) keys.add(partKey(r.key))
  }
  return keys
}

// ---- 物品选择 ----
const LIST_LIMIT = 100

const query = ref('')
const open = ref(false)
const activeIndex = ref(-1)
const pickerEl = ref<HTMLElement | null>(null)
const inputEl = ref<HTMLInputElement | null>(null)
const listEl = ref<HTMLElement | null>(null)
const selected = ref<PickerItem[]>([])

const suggestions = computed(() => {
  const q = query.value.trim().toLowerCase()
  const matched = q ? index.value.filter((it) => it.name.toLowerCase().includes(q)) : index.value
  return matched.slice(0, LIST_LIMIT)
})

function addItem(item: PickerItem) {
  if (!selected.value.some((s) => s.key === item.key)) {
    selected.value = [...selected.value, item]
  }
  query.value = ''
  closeList()
}

function removeItem(key: string) {
  selected.value = selected.value.filter((s) => s.key !== key)
}

function clearAll() {
  selected.value = []
}

function openList() {
  open.value = true
}

function closeList() {
  open.value = false
  activeIndex.value = -1
}

function toggleList() {
  if (open.value) {
    closeList()
  } else {
    open.value = true
    inputEl.value?.focus()
  }
}

function clearQuery() {
  query.value = ''
  activeIndex.value = -1
  open.value = true
}

function onInput() {
  activeIndex.value = -1
  open.value = true
}

function onFocusOut(e: FocusEvent) {
  if (!pickerEl.value?.contains(e.relatedTarget as Node | null)) closeList()
}

async function moveActive(delta: number) {
  if (!open.value) {
    open.value = true
    return
  }
  const len = suggestions.value.length
  if (!len) return
  activeIndex.value = (activeIndex.value + delta + len) % len
  await nextTick()
  listEl.value?.querySelector('.is-active')?.scrollIntoView({ block: 'nearest' })
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === 'ArrowDown') {
    e.preventDefault()
    void moveActive(1)
  } else if (e.key === 'ArrowUp') {
    e.preventDefault()
    void moveActive(-1)
  } else if (e.key === 'Enter') {
    e.preventDefault()
    const it = suggestions.value[activeIndex.value] ?? suggestions.value[0]
    if (it) addItem(it)
  } else if (e.key === 'Escape') {
    closeList()
  }
}

// ---- 匹配 ----
interface MatchedRelic {
  relic: RelicRow
  matched: Set<string>
}

/** 某个选中物品对应的遗物（含命中的奖励 uniqueName）。 */
function relicsFor(item: PickerItem): MatchedRelic[] {
  const keys = item.kind === 'part' ? null : partKeysFor(item)
  const out: MatchedRelic[] = []
  for (const relic of matchableRelics.value) {
    const matched = new Set<string>()
    for (const rw of relic.rewards) {
      const hit = keys ? keys.has(partKey(rw.uniqueName)) : rw.uniqueName === item.key
      if (hit) matched.add(rw.uniqueName)
    }
    if (matched.size) out.push({ relic, matched })
  }
  return out
}

const groups = computed(() => selected.value.map((item) => ({ item, rows: relicsFor(item) })))

const mode = ref<'union' | 'intersection'>('union')

/** 并集去重后的遗物（同一遗物跨多个选中物品只计一次）。 */
const unionRows = computed<MatchedRelic[]>(() => {
  const map = new Map<string, MatchedRelic>()
  for (const g of groups.value) {
    for (const row of g.rows) {
      const entry = map.get(row.relic.uniqueName)
      if (entry) {
        for (const u of row.matched) entry.matched.add(u)
      } else {
        map.set(row.relic.uniqueName, { relic: row.relic, matched: new Set(row.matched) })
      }
    }
  }
  return [...map.values()]
})

const intersectRows = computed<MatchedRelic[]>(() => {
  if (selected.value.length < 2) return []
  const counts = new Map<string, { relic: RelicRow; matched: Set<string>; hits: number }>()
  for (const g of groups.value) {
    for (const { relic, matched } of g.rows) {
      const entry = counts.get(relic.uniqueName)
      if (entry) {
        entry.hits += 1
        for (const u of matched) entry.matched.add(u)
      } else {
        counts.set(relic.uniqueName, { relic, matched: new Set(matched), hits: 1 })
      }
    }
  }
  const need = selected.value.length
  return [...counts.values()].filter((e) => e.hits === need)
})

const totalMatched = computed(() => unionRows.value.length)
</script>

<template>
  <section class="view active" id="view-relic-lookup" data-od-id="relic-lookup">
    <div class="page-head">
      <p class="eyebrow">数据库 · 遗物</p>
      <h1 class="h2">遗物检索</h1>
      <p class="lead">选择一个或多个部件、战甲或武器，查询可以产出它们的虚空遗物。</p>
    </div>

    <div class="picker" ref="pickerEl" @focusout="onFocusOut">
      <div class="picker-field">
        <div class="picker-control" :class="{ 'is-open': open }">
          <svg
            class="picker-search-icon"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
          >
            <circle cx="11" cy="11" r="7" />
            <path d="M20 20l-3.5-3.5" />
          </svg>
          <input
            ref="inputEl"
            v-model="query"
            id="relic-lookup-search"
            class="picker-input"
            type="text"
            placeholder="搜索部件 / 战甲 / 武器…"
            autocomplete="off"
            role="combobox"
            aria-controls="relic-lookup-options"
            :aria-expanded="open ? 'true' : 'false'"
            @input="onInput"
            @focus="openList"
            @keydown="onKeydown"
          />
          <button v-if="query" class="picker-clear" type="button" title="清空" @click="clearQuery">
            ×
          </button>
          <button
            class="picker-toggle"
            type="button"
            title="展开 / 收起"
            :aria-expanded="open ? 'true' : 'false'"
            @click="toggleList"
          >
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8">
              <path d="M6 9l6 6 6-6" />
            </svg>
          </button>
        </div>
        <div v-if="open" ref="listEl" id="relic-lookup-options" class="picker-list" role="listbox">
          <button
            v-for="(it, i) in suggestions"
            :key="it.kind + it.key"
            class="picker-item"
            :class="{ 'is-active': i === activeIndex }"
            type="button"
            role="option"
            :aria-selected="i === activeIndex ? 'true' : 'false'"
            @mousedown.prevent="addItem(it)"
            @mousemove="activeIndex = i"
          >
            <span class="picker-kind">{{ KIND_LABEL[it.kind] }}</span>
            <img v-if="it.img" class="picker-img" :src="it.img" alt="" loading="lazy" />
            <span class="picker-name">{{ it.name }}</span>
          </button>
          <p v-if="!suggestions.length" class="picker-empty">没有匹配的物品</p>
          <p v-else-if="index.length > suggestions.length" class="picker-more">
            共 {{ index.length }} 项，继续输入以缩小范围
          </p>
        </div>
      </div>

      <div v-if="selected.length" class="chips">
        <span v-for="it in selected" :key="it.key" class="chip">
          <img v-if="it.img" class="chip-img" :src="it.img" alt="" loading="lazy" />
          <span class="chip-kind">{{ KIND_LABEL[it.kind] }}</span>
          <span class="chip-name">{{ it.name }}</span>
          <button class="chip-x" type="button" title="移除" @click="removeItem(it.key)">×</button>
        </span>
        <button class="btn btn-secondary btn-sm" type="button" @click="clearAll">清空</button>
      </div>
    </div>

    <p v-if="!selected.length" class="db-empty">请先在上方搜索并选择至少一个物品。</p>

    <template v-else>
      <div class="page-tools">
        <div class="tabs" role="tablist" aria-label="结果模式">
          <button
            class="tab"
            :class="{ active: mode === 'union' }"
            role="tab"
            :aria-selected="mode === 'union' ? 'true' : 'false'"
            @click="mode = 'union'"
          >
            并集
          </button>
          <button
            class="tab"
            :class="{ active: mode === 'intersection' }"
            role="tab"
            :aria-selected="mode === 'intersection' ? 'true' : 'false'"
            @click="mode = 'intersection'"
          >
            交集
          </button>
        </div>
        <div class="spacer"></div>
        <span class="meta">
          {{ mode === 'union' ? totalMatched : intersectRows.length }} 个遗物
        </span>
      </div>

      <template v-if="mode === 'union'">
        <section v-for="g in groups" :key="g.item.key" class="group">
          <div class="group-head">
            <img v-if="g.item.img" class="group-img" :src="g.item.img" alt="" loading="lazy" />
            <span class="tag">{{ KIND_LABEL[g.item.kind] }}</span>
            <h3 class="h3">{{ g.item.name }}</h3>
            <span class="meta">{{ g.rows.length }} 个遗物</span>
          </div>
          <div v-if="g.rows.length" class="db-grid relics">
            <RelicCard
              v-for="row in g.rows"
              :key="row.relic.uniqueName"
              :relic="row.relic"
              :matched="row.matched"
            />
          </div>
          <p v-else class="db-empty">没有遗物产出该物品。</p>
        </section>
      </template>

      <template v-else>
        <div v-if="intersectRows.length" class="db-grid relics">
          <RelicCard
            v-for="row in intersectRows"
            :key="row.relic.uniqueName"
            :relic="row.relic"
            :matched="row.matched"
          />
        </div>
        <p v-else class="db-empty">
          {{
            selected.length < 2
              ? '请至少选择两个物品以查看交集。'
              : '没有遗物同时产出全部选中物品。'
          }}
        </p>
      </template>
    </template>
  </section>
</template>

<style scoped>
.picker {
  margin-bottom: 1rem;
}
.picker-field {
  position: relative;
  max-width: 520px;
}
.picker-control {
  display: flex;
  align-items: center;
  gap: 8px;
  height: 36px;
  padding: 0 6px 0 10px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--surface);
  transition: border-color 0.15s;
}
.picker-control.is-open,
.picker-control:focus-within {
  border-color: var(--accent);
}
.picker-search-icon {
  flex: none;
  width: 16px;
  height: 16px;
  color: var(--muted);
}
.picker-input {
  flex: 1;
  min-width: 0;
  height: 100%;
  border: 0;
  outline: 0;
  background: transparent;
  color: var(--fg);
  font: inherit;
  font-size: 13.5px;
}
.picker-clear,
.picker-toggle {
  display: inline-grid;
  place-items: center;
  flex: none;
  width: 26px;
  height: 26px;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
}
.picker-clear:hover,
.picker-toggle:hover {
  color: var(--fg);
  background: var(--fg-soft);
}
.picker-toggle svg {
  width: 16px;
  height: 16px;
  transition: transform 0.15s;
}
.picker-control.is-open .picker-toggle svg {
  transform: rotate(180deg);
}
.picker-list {
  position: absolute;
  z-index: 20;
  inset-inline: 0;
  top: calc(100% + 4px);
  max-height: 320px;
  overflow-y: auto;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--surface);
  box-shadow: 0 12px 28px color-mix(in oklch, var(--shadow-tint, #000) 24%, transparent);
}
.picker-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 8px 12px;
  border: 0;
  background: transparent;
  color: var(--fg);
  text-align: left;
  cursor: pointer;
}
.picker-item:hover,
.picker-item.is-active {
  background: var(--fg-soft);
}
.picker-kind {
  flex: none;
  width: 40px;
  font-size: 11px;
  color: var(--muted);
}
.picker-img {
  width: 28px;
  height: 28px;
  object-fit: contain;
  flex: none;
}
.picker-name {
  font-size: 14px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.picker-empty {
  margin: 0;
  padding: 10px 12px;
  color: var(--muted);
  font-size: 13px;
}
.picker-more {
  margin: 0;
  padding: 8px 12px;
  border-top: 1px solid var(--border);
  color: var(--muted);
  font-size: 12px;
}
.chips {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-top: 12px;
}
.chip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 3px 6px 3px 8px;
  border: 1px solid var(--border);
  border-radius: 999px;
  background: var(--surface);
  font-size: 12.5px;
}
.chip-img {
  width: 20px;
  height: 20px;
  object-fit: contain;
}
.chip-kind {
  color: var(--muted);
  font-size: 11px;
}
.chip-name {
  max-width: 240px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.chip-x {
  display: inline-grid;
  place-items: center;
  width: 18px;
  height: 18px;
  border: 0;
  border-radius: 999px;
  background: var(--fg-soft);
  color: var(--muted);
  cursor: pointer;
  font-size: 14px;
  line-height: 1;
}
.chip-x:hover {
  color: var(--fg);
}
.group {
  margin-bottom: 2rem;
}
.group-head {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-bottom: 12px;
}
.group-head .meta {
  margin-left: auto;
}
.group-img {
  width: 40px;
  height: 40px;
  object-fit: contain;
}
</style>
