<script setup lang="ts">
import { onBeforeUnmount, ref } from 'vue'
import { search_langs, type LangItem } from '@/api/langs'

/**
 * 语言键输入 + 译文搜索。
 *
 * 上面的输入框就是 `modelValue`（可直接编辑/粘贴语言键）；下面的搜索框按译文
 * 搜索语言表，点击结果会把对应语言键写回 `modelValue`。
 */
const props = withDefaults(
  defineProps<{
    modelValue: string
    placeholder?: string
  }>(),
  { placeholder: '/Lotus/Language/…' },
)
const emit = defineEmits<{
  'update:modelValue': [value: string]
}>()

const q = ref('')
const results = ref<LangItem[]>([])
const searched = ref(false)
let timer: ReturnType<typeof setTimeout> | null = null

function onSearch(e: Event) {
  q.value = (e.target as HTMLInputElement).value
  searched.value = false
  if (timer) clearTimeout(timer)
  const keyword = q.value.trim()
  if (!keyword) {
    results.value = []
    return
  }
  timer = setTimeout(async () => {
    try {
      const res = await search_langs(keyword, 0, 10)
      results.value = res.data?.items ?? []
    } catch {
      results.value = []
    }
    searched.value = true
  }, 300)
}

function pick(item: LangItem) {
  emit('update:modelValue', item.unique_name)
  q.value = ''
  results.value = []
  searched.value = false
}

onBeforeUnmount(() => {
  if (timer) clearTimeout(timer)
})
</script>

<template>
  <div class="flex flex-col gap-1.5">
    <input
      class="input"
      :value="props.modelValue"
      :placeholder="props.placeholder"
      @input="emit('update:modelValue', ($event.target as HTMLInputElement).value)"
    />
    <input class="input" :value="q" placeholder="搜索译文以选择语言键…" @input="onSearch" />
    <div
      v-if="results.length"
      class="flex flex-col border border-border rounded-md overflow-hidden max-h-60 overflow-y-auto"
    >
      <button
        v-for="it in results"
        :key="it.unique_name"
        type="button"
        class="flex w-full items-center justify-between gap-3 border-0 bg-transparent px-2.5 py-1.5 text-left text-fg cursor-pointer hover:bg-fg-soft"
        @click="pick(it)"
      >
        <code class="text-[12px]">{{ it.unique_name }}</code>
        <span class="text-[12px] text-muted">{{ it.value }}</span>
      </button>
    </div>
    <div v-else-if="q.trim() && searched" class="text-[12px] text-muted">没有匹配的语言键。</div>
  </div>
</template>
