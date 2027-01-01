import { mount } from 'svelte';
import { installDiagCapture } from '@3pino/app-kit-web/diag';
import './app.css';
import App from './App.svelte';
import { restoreScreenAfterUpdate } from './lib/restore';
import { theme } from './lib/theme';

installDiagCapture();

// The last theme's CSS is applied at once, before the first screen
void theme.start();

restoreScreenAfterUpdate();

mount(App, { target: document.getElementById('app')! });
