<script setup lang="ts">
import { onBeforeUnmount, reactive, ref, onMounted } from 'vue'
import DataPager from '@/components/DataPager.vue'
import ClearableInput from '@/components/ClearableInput.vue'
import LangKeySearch from '@/components/LangKeySearch.vue'
import { useUiStore } from '@/stores/ui'
import {
  delete_wire_entry,
  list_wire_entries,
  set_wire_entry,
  type WireEntry,
} from '@/api/wire'
import { get_lang_items } from '@/api/langs'

const ui = useUiStore()

const query = ref('')
const page = ref(1)
const size = ref(20)
const total = ref(0)
const rows = ref<WireEntry[]>([])
const loading = ref(false)
/** 每个 `uniqueName@@prop` 行的编辑值 */
const drafts = reactive<Record<string, string>>({})
/** 当前页语言键的译文缓存 */
const langs = ref<Record<string, string | null | undefined>>({})

const newRow = reactive({ unique_name: '', prop: '', key: '' })
const adding = ref(false)

const rk = (row: WireEntry) => `${row.unique_name}@@${row.prop}`

function errorText(err: unknown, fallback: string): string {
  const e = err as { response?: { data?: { msg?: string; message?: string } } }
  return e?.response?.data?.msg || e?.response?.data?.message || fallback
}

async function loadValues() {
  const keys = new Set<string>()
  for (const row of rows.value) keys.add(row.key)
  if (!keys.size) return
  try {
    const map = await get_lang_items([...keys])
    langs.value = { ...langs.value, ...map }
  } catch {
    /* 译文缺失不影响编辑器 */
  }
}

async function load() {
  loading.value = true
  try {
    const res = await list_wire_entries(query.value.trim(), page.value - 1, size.value)
    rows.value = res.data?.items ?? []
    total.value = res.data?.total ?? 0
    for (const row of rows.value) drafts[rk(row)] = row.key
    await loadValues()
  } catch {
    ui.toast('err', '加载失败', '无法读取 wire.json。')
  } finally {
    loading.value = false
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

function onSizeChange(s: number) {
  size.value = s
  page.value = 1
  load()
}

function onPage(p: number) {
  page.value = p
  load()
}

async function save(row: WireEntry) {
  const key = (drafts[rk(row)] ?? '').trim()
  if (!key) {
    ui.toast('err', '缺少语言键', '请填写或搜索选择一个语言键。')
    return
  }
  try {
    await set_wire_entry(row.unique_name, row.prop, key)
    ui.toast('ok', '已保存', `${row.unique_name}@${row.prop} → ${key}`)
    await load()
  } catch (err) {
    ui.toast('err', '保存失败', errorText(err, '无法写入该映射。'))
  }
}

function remove(row: WireEntry) {
  ui.askConfirm(
    '删除映射',
    `确定删除 ${row.unique_name}@${row.prop} 的映射？重新加载后会重新尝试自动识别。`,
    async () => {
      try {
        await delete_wire_entry(row.unique_name, row.prop)
        ui.toast('info', '已删除', `${row.unique_name}@${row.prop}`)
        await load()
      } catch (err) {
        ui.toast('err', '删除失败', errorText(err, '无法删除该映射。'))
      }
    },
  )
}

async function add() {
  const unique_name = newRow.unique_name.trim()
  const prop = newRow.prop.trim()
  const key = newRow.key.trim()
  if (!unique_name || !prop || !key) {
    ui.toast('err', '信息不完整', 'uniqueName、属性路径和语言键都需要填写。')
    return
  }
  adding.value = true
  try {
    await set_wire_entry(unique_name, prop, key)
    ui.toast('ok', '已新增', `${unique_name}@${prop} → ${key}`)
    newRow.unique_name = ''
    newRow.prop = ''
    newRow.key = ''
    page.value = 1
    await load()
  } catch (err) {
    ui.toast('err', '新增失败', errorText(err, '无法写入该映射。'))
  } finally {
    adding.value = false
  }
}

onMounted(load)
onBeforeUnmount(() => {
  if (searchTimer) clearTimeout(searchTimer)
})
</script>

<template>
  <div class="flex flex-col gap-4">
    <div class="border border-border rounded-lg bg-surface px-3.5 py-3">
      <div class="text-[13px] font-medium">新增 / 覆盖一条映射</div>
      <div class="mt-2 grid gap-2 md:grid-cols-2">
        <input
          v-model="newRow.unique_name"
          class="input"
          placeholder="uniqueName，例如 /Lotus/Upgrades/Mods/..."
        />
        <input v-model="newRow.prop" class="input" placeholder="属性路径，例如 name / levelStats.0.stats.0" />
      </div>
      <div class="mt-2">
        <LangKeySearch v-model="newRow.key" />
      </div>
      <div class="mt-2">
        <button class="btn btn-primary" :disabled="adding" @click="add">保存映射</button>
      </div>
    </div>

    <div class="page-tools">
      <ClearableInput
        v-model="query"
        id="wire-entry-search"
        placeholder="搜索 uniqueName / 属性路径 / 语言键…"
        @input="onSearchInput"
        @clear="onClearInput"
      />
      <button class="btn btn-secondary" :disabled="loading" @click="load">刷新</button>
      <div class="spacer"></div>
      <span class="meta">共 {{ total }} 条映射</span>
    </div>

    <div class="flex flex-col gap-3">
      <div v-if="loading" class="p-6 text-center text-muted">正在加载…</div>
      <div v-else-if="!rows.length" class="p-6 text-center text-muted">没有匹配的映射。</div>
      <template v-else>
        <article
          v-for="row in rows"
          :key="rk(row)"
          class="border border-border rounded-lg bg-surface px-3.5 py-3"
        >
          <div class="flex items-center gap-2.5 flex-wrap">
            <code class="text-[12px] break-all">{{ row.unique_name }}</code>
            <span class="tag">{{ row.prop }}</span>
            <span class="text-[12px] text-muted">
              当前译文：{{ langs[row.key] || '（无译文）' }}
            </span>
          </div>
          <div class="mt-2">
            <LangKeySearch v-model="drafts[rk(row)]" />
          </div>
          <div class="mt-2 flex items-center gap-2">
            <button class="btn btn-primary" @click="save(row)">保存</button>
            <button class="btn btn-secondary" @click="remove(row)">删除映射</button>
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
  </div>
</template>
