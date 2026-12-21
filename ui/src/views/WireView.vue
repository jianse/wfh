<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, reactive, ref } from 'vue'
import DataPager from '@/components/DataPager.vue'
import ClearableInput from '@/components/ClearableInput.vue'
import WireEntriesPanel from '@/components/WireEntriesPanel.vue'
import { useUiStore } from '@/stores/ui'
import { list_wire_pending, resolve_wire, set_wire_unclear, type WirePending } from '@/api/wire'
import { get_lang_items, search_langs, type LangItem } from '@/api/langs'
import { reload } from '@/api/deps'

const ui = useUiStore()
/** pending = 自动识别失败的条目；entries = wire.json 里全部已写入的映射 */
const mode = ref<'pending' | 'entries'>('pending')

const page = ref(1)
const size = ref(20)
const total = ref(0)
const rows = ref<WirePending[]>([])
const loading = ref(false)
const reloading = ref(false)
const query = ref('')
/** 存疑筛选：'' 全部 / 'unclear' 仅存疑 / 'clear' 排除存疑 */
const unclearFilter = ref('')

/** 候选项 / 搜索结果的译文缓存（后端取不到的键为 null） */
const langs = ref<Record<string, string | null | undefined>>({})
/** 每行单选的候选项 */
const selected = reactive<Record<string, string>>({})
/** 每行的搜索词 */
const searching = reactive<Record<string, string>>({})
/** 每行的搜索结果 */
const results = reactive<Record<string, LangItem[]>>({})
/** 每行是否已完成一次搜索（用于提示无结果） */
const searched = reactive<Record<string, boolean>>({})

const rowTimers: Record<string, ReturnType<typeof setTimeout>> = {}

const emptyText = computed(() => (query.value.trim() ? '没有匹配的条目。' : '没有待处理的条目。'))

const rk = (row: WirePending) => `${row.unique_name}@@${row.prop}`

async function load() {
  loading.value = true
  const q = query.value.trim()
  const unclear = unclearFilter.value === '' ? undefined : unclearFilter.value === 'unclear'
  try {
    const res = await list_wire_pending(q, page.value - 1, size.value, unclear)
    rows.value = res.data?.items ?? []
    total.value = res.data?.total ?? 0
    await loadTranslations()
  } catch {
    ui.toast('err', '加载失败', '无法获取待处理条目。')
  } finally {
    loading.value = false
  }
}

async function loadTranslations() {
  const keys = new Set<string>()
  for (const row of rows.value) {
    for (const candidate of row.candidates) keys.add(candidate)
  }
  if (!keys.size) return
  try {
    const map = await get_lang_items([...keys])
    langs.value = { ...langs.value, ...map }
  } catch {
    /* 译文缺失不影响选择 */
  }
}

let searchTimer: ReturnType<typeof setTimeout> | null = null
function onSearchInput(e?: Event) {
  if (e instanceof InputEvent && e.isComposing) return
  page.value = 1
  if (searchTimer) clearTimeout(searchTimer)
  searchTimer = setTimeout(load, 300)
}

function onClearInput() {
  if (searchTimer) clearTimeout(searchTimer)
  page.value = 1
  load()
}

function onFilterChange() {
  page.value = 1
  load()
}

function onSizeChange(s: number) {
  size.value = s
  page.value = 1
  load()
}

function onPage(p: number) {
  page.value = p
  load()
}

function onRowSearch(row: WirePending, e: Event) {
  const key = rk(row)
  searching[key] = (e.target as HTMLInputElement).value
  searched[key] = false
  if (rowTimers[key]) clearTimeout(rowTimers[key])
  rowTimers[key] = setTimeout(async () => {
    const q = (searching[key] ?? '').trim()
    if (!q) {
      results[key] = []
      return
    }
    try {
      const res = await search_langs(q, 0, 10)
      results[key] = res.data?.items ?? []
    } catch {
      results[key] = []
    }
    searched[key] = true
  }, 300)
}

async function resolve(row: WirePending, key?: string) {
  if (!key) return
  try {
    await resolve_wire(row.unique_name, row.prop, key)
    ui.toast('ok', '已保存', `${row.unique_name}@${row.prop} → ${key}`)
    if (rows.value.length === 1 && page.value > 1) page.value--
    await load()
  } catch {
    ui.toast('err', '保存失败', '无法写入该决定。')
  }
}

function resolveSelected(row: WirePending) {
  resolve(row, selected[rk(row)])
}

async function toggleUnclear(row: WirePending) {
  try {
    await set_wire_unclear(row.unique_name, row.prop, !row.unclear)
    ui.toast('info', row.unclear ? '已取消存疑' : '已标记为存疑', `${row.unique_name}@${row.prop}`)
    await load()
  } catch {
    ui.toast('err', '操作失败', '无法更新存疑标记。')
  }
}

function doReload() {
  ui.askConfirm(
    '重新加载数据',
    '将重新拉取 public export 并按最新语言映射重新解析，可能耗时较久。确定继续？',
    async () => {
      reloading.value = true
      try {
        await reload()
        ui.toast('ok', '已重新加载', '数据已按最新语言映射重新解析。')
        await load()
      } catch {
        ui.toast('err', '重新加载失败', '请稍后重试。')
      } finally {
        reloading.value = false
      }
    },
  )
}

onMounted(load)
onBeforeUnmount(() => {
  if (searchTimer) clearTimeout(searchTimer)
  for (const timer of Object.values(rowTimers)) clearTimeout(timer)
})
</script>

<template>
  <section class="view active" id="view-wire" data-od-id="wire">
    <div class="page-head">
      <p class="eyebrow">管理后台 · 语言映射</p>
      <h1 class="h2">语言映射修正</h1>
      <p class="lead">
        自动识别无法确定唯一语言键的条目列在「待处理」中；已经写入 wire.json 的映射（包括自动匹配和人工修正的）可以在「全部映射」里检索、修改或删除。保存后写入映射文件，点击「重新加载」后对导出生效。
      </p>
    </div>

    <div class="page-tools">
      <button
        class="btn"
        :class="mode === 'pending' ? 'btn-primary' : 'btn-secondary'"
        @click="mode = 'pending'"
      >
        待处理
      </button>
      <button
        class="btn"
        :class="mode === 'entries' ? 'btn-primary' : 'btn-secondary'"
        @click="mode = 'entries'"
      >
        全部映射
      </button>
      <button class="btn btn-primary" :disabled="reloading" @click="doReload">重新加载</button>
    </div>

    <template v-if="mode === 'pending'">
      <div class="page-tools">
      <ClearableInput
        v-model="query"
        id="wire-search"
        placeholder="搜索物品 / 属性 / 原文…"
        @input="onSearchInput"
        @clear="onClearInput"
      />
      <button class="btn btn-secondary" :disabled="loading" @click="load">刷新</button>
      <select v-model="unclearFilter" class="input" id="wire-unclear" @change="onFilterChange">
        <option value="">全部</option>
        <option value="unclear">仅存疑</option>
        <option value="clear">排除存疑</option>
      </select>
      <div class="spacer"></div>
      <span class="meta">共 {{ total }} 条待处理</span>
    </div>

    <div class="flex flex-col gap-3">
      <div v-if="loading" class="p-6 text-center text-muted">正在加载…</div>
      <div v-else-if="!rows.length" class="p-6 text-center text-muted">{{ emptyText }}</div>
      <template v-else>
        <article
          v-for="row in rows"
          :key="rk(row)"
          class="border border-border rounded-lg bg-surface px-3.5 py-3"
          :class="{ 'opacity-60': row.unclear }"
        >
          <div class="flex items-center gap-2.5 flex-wrap">
            <code class="text-[12px] break-all">{{ row.unique_name }}</code>
            <span class="tag">{{ row.prop }}</span>
            <span v-if="row.reason" class="tag">{{ row.reason }}</span>
            <span v-if="row.unclear" class="tag">存疑</span>
          </div>
          <div class="mt-1.5 text-[13px] text-muted">
            原文：<span class="text-fg">{{ row.raw }}</span>
          </div>

          <div v-if="row.candidates.length" class="mt-2.5 flex flex-col gap-1">
            <label
              v-for="c in row.candidates"
              :key="c"
              class="flex items-center gap-2 text-[13px] cursor-pointer"
            >
              <input type="radio" :name="rk(row)" :value="c" v-model="selected[rk(row)]" />
              <span class="text-[12px]">{{ c }}</span>
              <span class="text-muted">{{ langs[c] || '（无译文）' }}</span>
            </label>
          </div>

          <div v-else class="mt-2.5 flex flex-col gap-1.5">
            <input
              class="input"
              :value="searching[rk(row)]"
              placeholder="搜索语言键或译文…"
              @input="onRowSearch(row, $event)"
            />
            <div
              v-if="(results[rk(row)] || []).length"
              class="flex flex-col border border-border rounded-md overflow-hidden max-h-60 overflow-y-auto"
            >
              <button
                v-for="it in results[rk(row)]"
                :key="it.unique_name"
                class="flex w-full items-center justify-between gap-3 border-0 bg-transparent px-2.5 py-1.5 text-left text-fg cursor-pointer hover:bg-fg-soft"
                @click="resolve(row, it.unique_name)"
              >
                <code class="text-[12px]">{{ it.unique_name }}</code>
                <span class="text-[12px] text-muted">{{ it.value }}</span>
              </button>
            </div>
            <div v-else-if="searching[rk(row)] && searched[rk(row)]" class="text-[12px] text-muted">
              没有匹配的语言键。
            </div>
          </div>

          <div class="mt-2.5 flex items-center gap-2">
            <button
              v-if="row.candidates.length"
              class="btn btn-primary"
              :disabled="!selected[rk(row)]"
              @click="resolveSelected(row)"
            >
              保存选择
            </button>
            <button class="btn btn-secondary" @click="toggleUnclear(row)">
              {{ row.unclear ? '取消存疑' : '标记为存疑' }}
            </button>
          </div>
        </article>
      </template>
    </div>

    <DataPager
      :page="page"
      :total="total"
      :size="size"
      :page-sizes="[20, 50, 100]"
      :disabled="loading"
      @size-change="onSizeChange"
      @go="onPage"
    />
    </template>

    <WireEntriesPanel v-else />
  </section>
</template>
