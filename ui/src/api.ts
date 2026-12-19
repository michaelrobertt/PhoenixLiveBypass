// Implementa `window.api`, a mesma superfície do preload original, sobre os comandos em Rust.
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';

const on = <T>(event: string) => (callback: (payload: T) => void) => {
  void listen<T>(event, (e) => callback(e.payload));
};

const api: Window['api'] = {
  activate: () => invoke('activate'),
  deactivate: () => invoke('deactivate'),
  restoreInternet: () => invoke('restore_internet'),
  restartBypass: () => invoke('restart_bypass'),
  getCompactWindow: () => invoke('get_compact_window'),
  setCompactWindow: (enabled) => invoke('set_compact_window', { enabled }),
  getDiscordClients: () => invoke('get_discord_clients'),
  setDiscordClient: (client) => invoke('set_discord_client', { client }),
  getStatus: () => invoke('get_status'),
  getVersion: () => invoke('get_version'),
  getStartup: () => invoke('get_startup'),
  setStartup: (enabled) => invoke('set_startup', { enabled }),
  startLogWatch: () => invoke('start_log_watch'),
  stopLogWatch: () => invoke('stop_log_watch'),
  getDiagnostic: (note) => invoke('get_diagnostic', { note }),
  openLogFolder: () => invoke('open_log_folder'),
  setDevLogWindow: (open) => invoke('set_dev_log_window', { open }),
  resizeWindow: (height) => void invoke('resize_window', { height }),
  setTheme: (theme) => void invoke('set_theme', { theme }),
  importWgConf: () => invoke('import_wg_conf'),
  importWgConfFile: (path) => invoke('import_wg_conf_file', { path }),
  getWgConfName: () => invoke('get_wg_conf_name'),
  testWgConf: () => invoke('test_wg_conf'),
  saveReport: (report) => invoke('save_report', { ...report }),
  getVpnMode: () => invoke('get_vpn_mode'),
  setVpnMode: (mode) => invoke('set_vpn_mode', { mode }),
  checkProtonSession: () => invoke('check_proton_session'),
  loginProton: (payload) => invoke('login_proton', { payload }),
  logoutProton: () => invoke('logout_proton'),
  optimizeProtonRoute: (requestId) => invoke('optimize_proton_route', { requestId }),
  discoverProtonRoutes: (requestId) => invoke('discover_proton_routes', { requestId }),
  selectProtonRoute: (server) => invoke('select_proton_route', { server }),
  cancelProtonOptimization: () => invoke('cancel_proton_optimization'),
  getProtonSettings: () => invoke('get_proton_settings'),
  setProtonSettings: (settings) => invoke('set_proton_settings', { settings }),
  getProtonPlan: () => invoke('get_proton_plan'),
  onLogChunk: on('log-chunk'),
  onDevLogWindowClosed: on('dev-log-window-closed'),
  onRefreshStatus: on('refresh-status'),
  onTunnelStats: on('tunnel-stats'),
  onProtonCaptchaStatus: on('proton-captcha-status'),
  onProtonOptimizationProgress: on('proton-optimization-progress'),
  onNotice: on('app-notice'),
  onProtonRouteChanged: on('proton-route-changed'),
  onFileDrop: (callback) => {
    void getCurrentWebview().onDragDropEvent(({ payload }) => {
      callback(payload.type, payload.type === 'drop' ? payload.paths : []);
    });
  },
};
window.api = api;

// `alert` do WebView mostra o endereço interno no título; usa a caixa de mensagem do Windows.
window.alert = (text?: unknown) => void invoke('show_message', { text: String(text ?? '') });

document.addEventListener('click', (event) => {
  const target = event.target as Element | null;
  const link = target?.closest<HTMLAnchorElement>('a[target="_blank"]');
  if (link) {
    event.preventDefault();
    void invoke('open_external', { url: link.href });
  }
  const action = target?.closest<HTMLElement>('[data-window]')?.dataset.window;
  if (action) void invoke('window_action', { action });
});
