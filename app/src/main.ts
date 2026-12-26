import { mount } from 'svelte';
import { installDiagCapture } from '@3pino/app-kit-web/diag';
import './app.css';
import App from './App.svelte';
import { restoreScreenAfterUpdate } from './lib/restore';

// The page's errors and warnings go into the diagnostic log (設定 → アプリについて → 診断ログ)
installDiagCapture();

restoreScreenAfterUpdate();

mount(App, { target: document.getElementById('app')! });
