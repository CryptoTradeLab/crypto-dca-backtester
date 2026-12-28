import { mount } from 'svelte'
import App from './app.svelte'

import './styles/tokens.css'
import './styles/base.css'
import './styles/ui-card.css'
import './styles/ui-button.css'
import './styles/ui-field.css'
import './styles/ui-table.css'
import './styles/ui-sidebar.css'
import './styles/ui-badge.css'

const app = mount(App, { target: document.getElementById('app')! })

export default app
