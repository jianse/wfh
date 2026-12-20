import { useObservable } from '@vueuse/rxjs'
import Dexie, { liveQuery, type EntityTable } from 'dexie'
import { computed, type ComputedRef, type Ref } from 'vue'
import type { Observable } from 'rxjs'
import { useGameLangStore } from '@/stores/gameLang'
import { isInterpolated, resolveInterpolated, type Interpolated } from '@/lib/neutral'

/**
 * A text as the export publishes it before it is rendered for a language:
 * a plain value (usually an internal language key) or an interpolated template.
 */
export type ExportedText = string | Interpolated

export type StoreName =
  | 'Warframes'
  | 'Weapons'
  | 'Upgrades'
  | 'Arcane'
  | 'Recipes'
  | 'Relics'
  | 'Manifest'
  | 'Resources'
  | 'Bounties'
  | 'Rewards'
  | 'FusionBundles'
  | 'Images'
export const RESOURCES_INCLUDED: StoreName[] = [
  'Warframes',
  'Weapons',
  'Upgrades',
  'Arcane',
  'Recipes',
  'Relics',
  'Manifest',
  'Resources',
  'Bounties',
  'Rewards',
  'FusionBundles',
  'Images',
]

interface LastUpdate {
  category: string
  last_update_time: Date
  total: number
}

interface Index {
  id: number
  content: string
  valid: boolean
}
export interface Warframe {
  /** uniqueName is the internal unique identifier of the warframe
   */
  uniqueName: string
  /** name is an identifier of warframe name, can be used to retrieve the actual name text from locale file
   */
  name: string
  parentName: string
  description: string
  icon: string
  productCategory: 'SpaceSuits' | 'Suits' | 'MechSuits'
  textureLocation: string
  health?: number
  shield?: number
  armor?: number
  power?: number
}

export interface RelicReward {
  // relic reward uniqueName
  rewardName: string
  rarity: 'UNCOMMON' | 'COMMON' | 'RARE'
  tier: number
  itemCount: number
  name?: string
  primeSellingPrice?: number
  textureLocation?: string
  uniqueName: string
}
export interface Relic {
  uniqueName: string
  name: string
  codexSecret: boolean
  description: string
  relicRewards: RelicReward[]
  tier: string
  prefixChar: string
  serial: number
  textureLocation: string
}

/**
 * 遗物的精炼等级。
 *
 * 同一件遗物在导出数据里有四个条目，靠 uniqueName 的后缀区分；`None` 表示没有
 * 后缀的特殊遗物（例如安魂 Omni）。
 */
export type RelicRefine = 'None' | 'Bronze' | 'Silver' | 'Gold' | 'Platinum'

/** 从遗物的 uniqueName 读出精炼等级。 */
export function relicRefine(uniqueName: string): RelicRefine {
  for (const level of ['Bronze', 'Silver', 'Gold', 'Platinum'] as const) {
    if (uniqueName.endsWith(level)) return level
  }
  return 'None'
}

/**
 * 从 uniqueName 里读出纪元代号（`T1`…`T5`），读不到返回空串。
 *
 * 导出数据里没有纪元字段，只有 `…/Projections/T4VoidProjection…` 这样的名字。
 */
export function relicTierCode(uniqueName: string): string {
  return /\/Projections\/(T\d)/.exec(uniqueName)?.[1] ?? ''
}

/**
 * 是否是默认展示的那一份遗物（普通）。
 *
 * 优良 / 无暇 / 光辉条目与普通条目内容相同，默认都不重复列出；没有后缀的特殊
 * 遗物（安魂 Omni）算作普通。
 */
export function isDefaultRelicRefine(refine: RelicRefine): boolean {
  return refine === 'Bronze' || refine === 'None'
}

export interface Resources {
  uniqueName: string
  name: string
  description: string
  codexSecret: boolean
  parentName: string
  excludeFromCodex: boolean
  primeSellingPrice?: number
  textureLocation: string
}

export interface Commons {
  uniqueName: string
}

export interface Manifest {
  uniqueName: string
  textureLocation: string
}

export interface Arcane {
  uniqueName: string
  name: string
  // description: string
  codexSecret: boolean
  // no rarity means common
  rarity?: 'UNCOMMON' | 'RARE' | 'LEGENDARY'
  levelStats: {
    stats: string[]
  }[]
  textureLocation: string
  inGame: boolean
  slot: string
}

interface Ingredient {
  /** like uniqueName */
  ItemType: string
  ItemCount: number
  ProductCategory: string
  /** category of the item the ingredient points at, e.g. `Resources` */
  category?: string
  /**
   * Display name of the ingredient.
   *
   * The backend copies it from the item it points at (`process_recipes`), so it
   * is already the right text once the selected game language has been applied —
   * or a language key, when the item has one.
   */
  ItemName?: string
  ItemDescription?: string
  /**
   * Fallback alias for the same value, used by the warframe-public-export-plus
   * shape the UI can also sync a category from (see `CATEGORY_SOURCE_MAP`).
   */
  name?: string
}

export interface Recipe {
  uniqueName: string
  resultType: string
  buildPrice: number
  buildTime: number
  skipBuildTimePrice: number
  consumeOnUse: boolean
  num: number
  codexSecret: boolean
  ingredients: Ingredient[]
  secretIngredients: Ingredient[]
  /** 产物的名字；蓝图名由它套 `BlueprintAndItem` 模板得到（见 `lib/blueprint.ts`） */
  name: string
  description: string
  textureLocation: string
}
interface CommonWeapon {
  name: string
  uniqueName: string
  codexSecret: boolean
  damagePerShot: number[]
  totalDamage: number
  description: string
  criticalChance: number
  criticalMultiplier: number
  procChance: number
  fireRate: number
  masteryReq: number
  productCategory: string
  slot?: number
  textureLocation: string
}

export interface WeaponPistols extends CommonWeapon {
  productCategory: 'Pistols'
  accuracy?: number
  omegaAttenuation: number
  noise?: string
  trigger?: string
  magazineSize?: number
  reloadTime?: number
  multishot?: number
  maxLevelCap?: number
  excludeFromCodex?: boolean
  // this field is for kitgun weapons
  primeOmegaAttenuation?: number
}

export interface WeaponMelee extends CommonWeapon {
  productCategory: 'Melee'
  omegaAttenuation: number
  blockingAngle?: number
  comboDuration?: number
  followThrough?: number
  range?: number
  slamAttack?: number
  slamRadialDamage?: number
  slamRadius?: number
  slideAttack?: number
  heavyAttackDamage?: number
  heavySlamAttack?: number
  heavySlamRadialDamage?: number
  heavySlamRadius?: number
  windUp?: number
  maxLevelCap?: number
}

export interface WeaponLongGun extends CommonWeapon {
  productCategory: 'LongGuns'
  accuracy: number
  omegaAttenuation: number
  noise: string
  trigger: string
  magazineSize?: number
  reloadTime: number
  multishot: number
  maxLevelCap?: number
}

export interface WeaponSpaceGun extends CommonWeapon {
  productCategory: 'SpaceGuns'
  accuracy: number
  omegaAttenuation: number
  noise: string
  trigger: string
  magazineSize: number
  reloadTime: number
  multishot: number
  maxLevelCap?: number
}

export interface WeaponSpaceMelee extends CommonWeapon {
  productCategory: 'SpaceMelee'
  omegaAttenuation: number
  blockingAngle: number
  comboDuration: number
  followThrough: number
  range: number
  slamAttack: number
  slamRadialDamage: number
  slamRadius: number
  slideAttack: number
  heavyAttackDamage: number
  heavySlamAttack: number
}

export interface WeaponAmp extends CommonWeapon {
  productCategory: 'OperatorAmps'
  accuracy: number
  omegaAttenuation: number
  noise: string
  trigger: string
  magazineSize: number
  reloadTime: number
  multishot: number
}

export interface WeaponSentinel extends CommonWeapon {
  productCategory: 'SentinelWeapons'
  accuracy?: number
  omegaAttenuation: number
  noise?: string
  trigger?: string
  magazineSize?: number
  reloadTime?: number
  sentinel: boolean
  multishot?: number
  excludeFromCodex?: boolean
  blockingAngle?: number
}

export interface WeaponSpecialItems extends CommonWeapon {
  productCategory: 'SpecialItems'
  omegaAttenuation: number
  blockingAngle?: number
  comboDuration?: number
  followThrough?: number
  range?: number
  slamAttack?: number
  slamRadialDamage?: number
  slamRadius?: number
  slideAttack?: number
  heavyAttackDamage?: number
  heavySlamAttack?: number
  heavySlamRadialDamage?: number
  heavySlamRadius?: number
  windUp?: number
  accuracy?: number
  noise?: string
  trigger?: string
  reloadTime?: number
  multishot?: number
  magazineSize?: number
}

export type Weapon =
  | WeaponPistols
  | WeaponMelee
  | WeaponLongGun
  | WeaponSpaceGun
  | WeaponSpaceMelee
  | WeaponAmp
  | WeaponSentinel
  | WeaponSpecialItems

export interface Upgrade {
  uniqueName: string
  name: string
  polarity:
    | 'AP_POWER'
    | 'AP_DEFENSE'
    | 'AP_TACTIC'
    | 'AP_ATTACK'
    | 'AP_WARD'
    | 'AP_UNIVERSAL'
    | 'AP_UMBRA'
    | 'AP_PRECEPT'
    | 'AP_ANY'
  rarity: 'COMMON' | 'UNCOMMON' | 'RARE' | 'LEGENDARY'
  codexSecret: boolean
  baseDrain: number
  fusionLimit: number
  compatName?: string
  type?: string
  description?: string[]
  tags?: string[]
  isUtility?: boolean
  /**
   * Effect lines per rank. The backend publishes an effect the game interpolates
   * a number into (`+15% 伤害`) as its template plus arguments; `translateKeys`
   * renders those into text, which is what a view reads here.
   */
  levelStats?: {
    stats: string[]
  }[]
  modSet?: string
  modSetValues?: number[]
  subType?: string
  excludeFromCodex?: boolean
  // riven mod only
  upgradeEntries?: {
    tag: string
    prefixTag: string
    suffixTag: string
    upgradeValues: {
      value: number
      locTag: string
    }[]
  }[]
  availableChallenges: {
    fullName: string
    description: string
    complications: {
      fullName: string
      description: string
    }[]
  }[]
  textureLocation: string
}

export interface WfPepEtag {
  url: string
  etag: string
}

/**
 * 奖励物品
 */
export interface RewardItem {
  /** 物品类型/唯一标识 */
  type: string
  /** 物品数量 */
  itemCount: number
  /** 掉落概率 (0-1) */
  probability: number
}

/**
 * 奖励表数据结构
 * 多个奖励以及每个奖励的掉落概率构成了一个奖励表
 */
export type RewardTable = RewardItem[]

/**
 * Rewards 数据结构
 * 键为奖励表唯一标识，值为奖励物品数组的数组（支持多轮奖励）
 */
export interface Rewards {
  uniqueName: string
  /**
   * 一个任务奖励可以由一个或多个奖励表构成，多个奖励表时，表示该任务包含多个奖励阶级，达成不同的条件会适用不同的奖励表中的奖励
   */
  value: RewardTable[]
}

/**
 * 赏金任务阶段，由一个或多个可能的赏金组成
 */
export type BountyStage = string[]

/**
 * Bounties 数据结构
 * 键为赏金任务唯一标识
 */
export interface Bounty extends BountiesValue {
  uniqueName: string
}

export interface BountiesValue {
  name: string
  description: string
  icon: string
  stages: BountyStage[]
}

export interface FusionBundle {
  uniqueName: string
  // value: {
  name: string
  description: string
  icon: string
  fusionPoints: number
  // }[]
}

export interface Image {
  uniqueName: string
  contentHash: string
}

const DB_NAME = 'wf-data'

export const db = new Dexie(DB_NAME) as Dexie & {
  index: EntityTable<Index, 'id'>
  wfPepEtag: EntityTable<WfPepEtag, 'url'>
  last_update: EntityTable<LastUpdate, 'category'>
  Warframes: EntityTable<Warframe, 'uniqueName'>
  Weapons: EntityTable<Weapon, 'uniqueName'>
  Upgrades: EntityTable<Upgrade, 'uniqueName'>
  Arcane: EntityTable<Arcane, 'uniqueName'>
  Recipes: EntityTable<Recipe, 'uniqueName'>
  Relics: EntityTable<Relic, 'uniqueName'>
  Manifest: EntityTable<Manifest, 'uniqueName'>
  Resources: EntityTable<Resources, 'uniqueName'>
  Rewards: EntityTable<Rewards, 'uniqueName'>
  Bounties: EntityTable<Bounty, 'uniqueName'>
  FusionBundles: EntityTable<FusionBundle, 'uniqueName'>
  Images: EntityTable<Image, 'uniqueName'>
}

db.version(1).stores({
  index: 'id, content, valid',
  wfPepEtag: 'url',
  last_update: 'category',
  Warframes: 'uniqueName, name',
  Weapons: 'uniqueName',
  Upgrades: 'uniqueName',
  Arcane: 'uniqueName',
  Recipes: 'uniqueName',
  Relics: 'uniqueName,order',
  Manifest: 'uniqueName',
  Resources: 'uniqueName',
  Rewards: 'uniqueName',
  Bounties: 'uniqueName',
  FusionBundles: 'uniqueName',
  Images: 'uniqueName',
})

export async function current_index() {
  const index = await db.index.get(0)
  return index?.content ?? undefined
}

export async function put(storeName: StoreName, params: object) {
  // @ts-expect-error TODO: params type should be more specific
  return await db[storeName].put(params)
}

export async function bulkPut(storeName: StoreName, params: object[]) {
  // @ts-expect-error TODO: params type should be more specific
  return await db[storeName].bulkPut(params)
}

export async function clear(storeName: StoreName) {
  return await db[storeName].clear()
}

export async function save_index(index: string) {
  return await db.index.put({ id: 0, content: index, valid: true })
}

export async function get_last_update_time(category: string) {
  return await db.last_update.get(category)
}

export async function set_last_update_time(
  category: string,
  last_update_time: Date,
  total: number,
) {
  return await db.last_update.put({ category, last_update_time, total })
}

export async function count_in_db(category: StoreName) {
  return await db[category].count()
}

/** 某一分类默认展示的记录数；遗物只算普通那一份。 */
async function count_displayed(category: StoreName): Promise<number> {
  if (category !== 'Relics') return await db[category].count()

  const keys = await db.Relics.toCollection().primaryKeys()
  return keys.filter((key) => isDefaultRelicRefine(relicRefine(key))).length
}

/** 各数据库分类的实时记录数（Dexie liveQuery，同步后自动更新）。 */
export const useOCounts = () =>
  useObservable(
    liveQuery(async () => {
      const counts = {} as Record<StoreName, number>
      for (const store of RESOURCES_INCLUDED) counts[store] = await count_displayed(store)
      return counts
    }) as unknown as Observable<Record<StoreName, number>>,
    { initialValue: {} as Record<StoreName, number> },
  )

/**
 * Replace every string that is one of the game's internal language keys with
 * its text in `table`, and render every interpolated value.
 *
 * A value that is not a key is returned unchanged, so this is safe to run over
 * any record. An interpolated text is rendered through the same table, so a view
 * that reads `levelStats[].stats[]` as text keeps working unchanged.
 */
function translateKeys<T>(value: T, table: Record<string, string>): T {
  if (typeof value === 'string') {
    return (table[value] ?? value) as unknown as T
  }
  if (isInterpolated(value)) {
    return resolveInterpolated(value, table) as unknown as T
  }
  if (Array.isArray(value)) {
    return value.map((item) => translateKeys(item, table)) as unknown as T
  }
  if (value !== null && typeof value === 'object') {
    const out: Record<string, unknown> = {}
    for (const [key, item] of Object.entries(value)) out[key] = translateKeys(item, table)
    return out as unknown as T
  }
  return value
}

/**
 * A dataset whose texts have been rendered for the selected game language.
 *
 * The published export data is language independent: a text value is an internal
 * language key (`/Lotus/Language/...`) or an interpolated template, and this type
 * is that data once [`translateKeys`] has turned both into display text — which
 * is why a view can keep declaring `string`.
 */
function useTranslated<T>(
  source: Readonly<Ref<T[]>>,
  arrange?: (items: T[]) => T[],
): ComputedRef<T[]> {
  const gameLang = useGameLangStore()
  return computed(() => {
    // `translateKeys` turns every language key *and* every interpolated value
    // into text, so the runtime shape is the declared one (`string` fields).
    const items = translateKeys(source.value, gameLang.table)
    return arrange ? arrange(items) : items
  })
}

/** Order by name the way the database ordered the raw values. */
function byName<T extends { name: string }>(a: T, b: T): number {
  return a.name < b.name ? -1 : a.name > b.name ? 1 : 0
}

export const useOManifest = () =>
  useTranslated(
    useObservable(liveQuery(() => db.Manifest.toArray()) as unknown as Observable<Manifest[]>, {
      initialValue: [],
    }),
  )

export const useOWarframes = () =>
  useTranslated(
    useObservable(liveQuery(() => db.Warframes.toArray()) as unknown as Observable<Warframe[]>, {
      initialValue: [],
    }),
    (items) => [...items].sort(byName),
  )

export const useOArcane = () =>
  useTranslated(
    useObservable(liveQuery(() => db.Arcane.toArray()) as unknown as Observable<Arcane[]>, {
      initialValue: [],
    }),
  )

export const useORelics = () =>
  useTranslated(
    useObservable(
      liveQuery(async () => await db.Relics.orderBy('order').toArray()) as unknown as Observable<
        Relic[]
      >,
      { initialValue: [] },
    ),
  )

export const BLUEPRINT_TEMPLATE_KEY = '/Lotus/Language/Items/BlueprintAndItem'

export const useORecipes = () =>{
  const gameLang = useGameLangStore()
  return useTranslated(
    useObservable(liveQuery(() => db.Recipes.toArray()) as unknown as Observable<Recipe[]>, {
      initialValue: [],
    }),
  )
}


export const useOWeapons = () =>
  useTranslated(
    useObservable(liveQuery(() => db.Weapons.toArray()) as unknown as Observable<Weapon[]>, {
      initialValue: [],
    }),
  )

export const useOUpgrades = () =>
  useTranslated(
    useObservable(liveQuery(() => db.Upgrades.toArray()) as unknown as Observable<Upgrade[]>, {
      initialValue: [],
    }),
  )

export const useOResources = () =>
  useTranslated(
    useObservable(liveQuery(() => db.Resources.toArray()) as unknown as Observable<Resources[]>, {
      initialValue: [],
    }),
  )

export const useORewards = () =>
  useTranslated(
    useObservable(liveQuery(() => db.Rewards.toArray()) as unknown as Observable<Rewards[]>, {
      initialValue: [],
    }),
  )

export const useOBounties = () =>
  useTranslated(
    useObservable(liveQuery(() => db.Bounties.toArray()) as unknown as Observable<Bounty[]>, {
      initialValue: [],
    }),
  )

/**
 * Find a Warframe by its uniqueName
 */
export async function findWarframe(uniqueName: string): Promise<Warframe | undefined> {
  return await db.Warframes.get(uniqueName)
}

/**
 * Find a Resource by its uniqueName
 */
export async function findResource(uniqueName: string): Promise<Resources | undefined> {
  return await db.Resources.get(uniqueName)
}

/**
 * Find Rewards by its uniqueName
 */
export async function findRewards(uniqueName: string): Promise<Rewards | undefined> {
  return await db.Rewards.get(uniqueName)
}

/**
 * Find Bounties by its uniqueName
 */
export async function findBounties(uniqueName: string): Promise<Bounty | undefined> {
  return await db.Bounties.get(uniqueName)
}

export type AnyItem =
  | { category: 'Weapons'; value: Weapon }
  | { category: 'Upgrades'; value: Upgrade }
  | { category: 'Arcane'; value: Arcane }
  | { category: 'Recipes'; value: Recipe }
  | { category: 'Relics'; value: Relic }
  | { category: 'Warframes'; value: Warframe }
  | { category: 'Resources'; value: Resources }
  | { category: 'Rewards'; value: Rewards }
  | { category: 'Bounties'; value: Bounty }
  | { category: 'FusionBundles'; value: FusionBundle }

/**
 * Find an item by its uniqueName
 */
export async function findItem(uniqueName1: string): Promise<AnyItem | undefined> {
  const uniqueName = uniqueName1.replace('/Lotus/StoreItems', '/Lotus')

  const resource = await db['Resources'].get(uniqueName)
  if (resource) {
    return { category: 'Resources', value: resource }
  }
  const reward = await db['Rewards'].get(uniqueName)
  if (reward) {
    return { category: 'Rewards', value: reward }
  }
  const bounties = await db['Bounties'].get(uniqueName)
  if (bounties) {
    return { category: 'Bounties', value: bounties }
  }
  const weapon = await db['Weapons'].get(uniqueName)
  if (weapon) {
    return { category: 'Weapons', value: weapon }
  }
  const upgrade = await db['Upgrades'].get(uniqueName)
  if (upgrade) {
    return { category: 'Upgrades', value: upgrade }
  }
  const arcane = await db['Arcane'].get(uniqueName)
  if (arcane) {
    return { category: 'Arcane', value: arcane }
  }
  const recipe = await db['Recipes'].get(uniqueName)
  if (recipe) {
    return { category: 'Recipes', value: recipe }
  }
  const relic = await db['Relics'].get(uniqueName)
  if (relic) {
    return { category: 'Relics', value: relic }
  }
  const warframe = await db['Warframes'].get(uniqueName)
  if (warframe) {
    return { category: 'Warframes', value: warframe }
  }
  const fusionBundle = await db['FusionBundles'].get(uniqueName)
  if (fusionBundle) {
    return { category: 'FusionBundles', value: fusionBundle }
  }
  return undefined
}

export async function findImage(uniqueName: string): Promise<Image | undefined> {
  const item = await db.Images.get(uniqueName)
  return item
}
