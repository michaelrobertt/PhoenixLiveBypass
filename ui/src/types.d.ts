// Contrato entre a interface e os comandos em Rust (src/commands.rs).
interface ProtonRouteInfo {
  server?: string;
  country?: string;
  city?: string;
  tier?: string;
  load?: number;
  score?: number;
  pingMs?: number;
}

interface ProtonOptimizationProgress extends ProtonRouteInfo {
  requestId: string;
  phase: 'ping';
  total: number;
  tested: number;
  succeeded: number;
  status?: 'success' | 'failed';
}

interface ImportResult { success: boolean; fileName?: string; error?: string }

interface Window {
  api: {
    activate(): Promise<void>;
    deactivate(): Promise<void>;
    restoreInternet(): Promise<{ ok: boolean; error?: string }>;
    restartBypass(): Promise<{ ok: boolean; error?: string }>;
    getCompactWindow(): Promise<boolean>;
    setCompactWindow(enabled: boolean): Promise<boolean>;
    getDiscordClients(): Promise<{ preferred: string; installed: Array<{ flavour: string; label: string }> }>;
    setDiscordClient(client: string): Promise<string>;
    getStatus(): Promise<string>;
    getVersion(): Promise<string>;
    getStartup(): Promise<boolean>;
    setStartup(enabled: boolean): Promise<{ success: boolean; error?: string }>;
    startLogWatch(): Promise<{ path: string }>;
    stopLogWatch(): Promise<boolean>;
    getDiagnostic(note: string): Promise<{ text: string; logPath: string }>;
    openLogFolder(): Promise<string>;
    setDevLogWindow(open: boolean): Promise<boolean>;
    resizeWindow(height: number): void;
    setTheme(theme: string): void;
    importWgConf(): Promise<ImportResult | null>;
    importWgConfFile(path: string): Promise<ImportResult>;
    getWgConfName(): Promise<string>;
    testWgConf(): Promise<{
      ok: boolean;
      endpoint?: string;
      resolvedIp?: string;
      exitInfo?: { ip?: string; country?: string } | null;
      active?: boolean;
      error?: string;
    }>;
    /** Salva o relato em um arquivo local e devolve o nome dele. */
    saveReport(report: { title: string; description: string; includeLogs: boolean }): Promise<string>;
    getVpnMode(): Promise<'proton' | 'custom'>;
    setVpnMode(mode: 'proton' | 'custom'): Promise<string>;
    checkProtonSession(): Promise<{ valid: boolean; code?: string; retryable?: boolean; error?: string }>;
    loginProton(payload: { username: string; password: string; twoFactorCode?: string }): Promise<{
      success: boolean;
      code?: string;
      message?: string;
      error?: string;
      retryable?: boolean;
    }>;
    logoutProton(): Promise<boolean>;
    optimizeProtonRoute(requestId: string): Promise<ProtonRouteInfo & { success: boolean; error?: string; cancelled?: boolean }>;
    discoverProtonRoutes(requestId: string): Promise<{
      success: boolean;
      measurementId?: string;
      routes?: ProtonRouteInfo[];
      error?: string;
    }>;
    selectProtonRoute(server: string): Promise<{ success: boolean; server?: string; pingMs?: number; error?: string }>;
    cancelProtonOptimization(): Promise<boolean>;
    getProtonSettings(): Promise<{
      username: string;
      autoFailover: boolean;
      avoidFreeMexico: boolean;
      routePreference: 'auto' | 'manual';
      /** Conta conectada e rota escolhida: dá para ativar sem consultar a Proton. */
      profileReady: boolean;
      routePreferencePrompt: boolean;
      lastServer: (ProtonRouteInfo & { manual?: boolean }) | null;
    }>;
    setProtonSettings(settings: {
      autoFailover?: boolean;
      avoidFreeMexico?: boolean;
      routePreference?: 'auto' | 'manual';
      routePreferencePrompted?: boolean;
    }): Promise<boolean>;
    getProtonPlan(): Promise<{ success: boolean; status: 'free' | 'premium' | 'unknown'; planTitle?: string; error?: string }>;
    onLogChunk(callback: (chunk: string) => void): void;
    onDevLogWindowClosed(callback: () => void): void;
    onRefreshStatus(callback: () => void): void;
    onTunnelStats(callback: (stats: {
      downMbps: number | null;
      upMbps: number | null;
      receivedBytes: number | null;
      sentBytes: number | null;
      pingMs: number | null;
    } | null) => void): void;
    onProtonCaptchaStatus(callback: (status: string) => void): void;
    onProtonOptimizationProgress(callback: (event: ProtonOptimizationProgress) => void): void;
    /** Aviso que vale em qualquer modo; texto vazio limpa. */
    onNotice(callback: (message: string) => void): void;
    onProtonRouteChanged(callback: () => void): void;
    onFileDrop(callback: (type: 'enter' | 'over' | 'drop' | 'leave', paths: string[]) => void): void;
  };
}
