import { mount } from 'svelte';
import App from './App.svelte';
import { applyTheme } from './theme.js';
import './style.css';

applyTheme();
mount(App, { target: document.getElementById('app') });
