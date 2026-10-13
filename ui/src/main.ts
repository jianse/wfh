import './assets/main.css'
import 'primeicons/primeicons.css'
// import 'virtual:uno.css'

import { createApp } from 'vue'
import { createPinia } from 'pinia'

import App from './App.vue'
import router from './router'

import PrimeVue from 'primevue/config'
import Aura from '@primeuix/themes/aura'
import ConfirmationService from 'primevue/confirmationservice'
import DialogService from 'primevue/dialogservice'
import ToastService from 'primevue/toastservice'
import piniaPluginPersistedstate from 'pinia-plugin-persistedstate'
import { useGameLangStore } from './stores/gameLang'
import { i18n } from './i18n'

const app = createApp(App)

app.use(i18n)

app.use(ToastService)
app.use(ConfirmationService)
app.use(DialogService)

const pinia = createPinia()
pinia.use(piniaPluginPersistedstate)
app.use(pinia)
app.use(router)
app.use(PrimeVue, {
  theme: {
    preset: Aura,
    options: {
      prefix: 'p',
      cssLayer: {
        name: 'primevue',
        order: 'theme, base, primevue',
      },
    },
  },
})

// Load the selected game language table (WeGame Chinese by default) before
// mounting, so names never render in the wrong language first. The table also
// becomes the vue-i18n message set, which is what resolves language keys.
// A failure is non-fatal: the export data already carries WeGame Chinese text.
const gameLang = useGameLangStore(pinia)
try {
  await gameLang.loadOptions()
  await gameLang.select(gameLang.current, i18n)
} catch (err) {
  console.warn('failed to load the game language table:', err)
}

app.mount('#app')
