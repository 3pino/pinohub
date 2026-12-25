import { mount } from 'svelte';
import { installDiagCapture } from '@3pino/app-kit-web/diag';
import './app.css';
import App from './App.svelte';

// The page's errors and warnings go into the diagnostic log (設定 → アプリについて → 診断ログ)
installDiagCapture();

mount(App, { target: document.getElementById('app')! });
