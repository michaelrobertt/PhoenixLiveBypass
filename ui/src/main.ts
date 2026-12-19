import './api';
import { gsap } from 'gsap';
import { protonMeasurementText } from './proton-measurement';
import { decideProtonSession, protonSessionUnverifiedMessage, type ProtonSessionVerdict } from './proton-session';
import { renderProtonCountryFlag } from './proton-flags';
import { ProtonRouteSelect, type ProtonRouteOption } from './proton-route-select';
import {
  isManualRouteActionable,
  isManualRouteSelectable,
  recommendManualRoute,
  reduceManualRouteEvent,
  shouldDiscoverProtonRoutesAfterPreferenceChange,
  shouldMeasurePingForRouteDiscovery,
  shouldShowProtonRoutePingFallbackFeedback,
  PROTON_ROUTE_PING_FALLBACK_FEEDBACK,
  sortManualRouteCandidates,
  type ManualRouteCandidate,
} from './proton-manual-selection';
import './style.css'
import { problemaNaDescricao } from './relato-descricao';

// ---------------------------------------------------------------------------
// Tema claro/escuro — persistido em localStorage e avisado ao main process
// (a janela precisa saber a cor de fundo).
// ---------------------------------------------------------------------------
const THEME_KEY = 'phoenixlivebypass-theme';

function applyTheme(theme: 'light' | 'dark') {
  document.documentElement.dataset.theme = theme;
  try {
    localStorage.setItem(THEME_KEY, theme);
  } catch {
    // localStorage pode falhar (perfil sem escrita); o tema ainda vale na sessao.
  }
  window.api.setTheme(theme);
}

function initTheme() {
  // Tema padrao: dark. So usa o claro se estiver salvo explicitamente.
  let theme: 'light' | 'dark' = 'dark';
  try {
    const saved = localStorage.getItem(THEME_KEY);
    if (saved === 'dark' || saved === 'light') theme = saved;
  } catch {
    // cai no default escuro
  }
  applyTheme(theme);
}

const statusIndicator = document.getElementById('statusIndicator')!;
const statusText = document.getElementById('statusText')!;
const statusTag = document.getElementById('statusTag')!;
const statusCard = document.getElementById('statusCard')!;
const toggleBtn = document.getElementById('toggleBtn') as HTMLButtonElement;
const btnText = document.getElementById('btnText')!;
const restoreInternetBtn = document.getElementById('restoreInternetBtn') as HTMLButtonElement | null;
const restartBypassBtn = document.getElementById('restartBypassBtn') as HTMLButtonElement | null;
let hasSelectedConf = false;
const appVersionEl = document.getElementById('appVersion');
const startupToggle = document.getElementById('startupToggle') as HTMLInputElement;
const compactWindowToggle = document.getElementById('compactWindowToggle') as HTMLInputElement | null;
const autoFailoverToggle = document.getElementById('autoFailoverToggle') as HTMLInputElement | null;
const avoidFreeMexicoToggle = document.getElementById('avoidFreeMexicoToggle') as HTMLInputElement | null;
const settingsBtn = document.getElementById('settingsBtn') as HTMLButtonElement | null;
const settingsDialog = document.getElementById('settingsDialog') as HTMLElement | null;
const settingsBackdrop = document.getElementById('settingsBackdrop') as HTMLElement | null;
const protonRoutePreferenceAuto = document.getElementById('protonRoutePreferenceAuto') as HTMLButtonElement | null;
const protonRoutePreferenceManual = document.getElementById('protonRoutePreferenceManual') as HTMLButtonElement | null;
const protonRoutePreferenceFeedback = document.getElementById('protonRoutePreferenceFeedback') as HTMLElement | null;
const settingsClose = document.getElementById('settingsClose') as HTMLButtonElement | null;
const discordClientSelect = document.getElementById('discordClientSelect') as HTMLSelectElement | null;
const discordClientHint = document.getElementById('discordClientHint') as HTMLElement | null;
const vpnImportBtn = document.getElementById('vpnImportBtn') as HTMLButtonElement | null;
const vpnConfigStatus = document.getElementById('vpnConfigStatus') as HTMLElement | null;
const vpnDropZone = document.getElementById('vpnDropZone') as HTMLElement | null;
const vpnDropFeedback = document.getElementById('vpnDropFeedback') as HTMLElement | null;

let currentState = 'INACTIVE';
// ---------------------------------------------------------------------------
// Configurações: o botão de canto abre o dialog com tema + notificações de
// update. O tema continua aplicando na hora.
// ---------------------------------------------------------------------------
function syncThemeOptions() {
  const atual = document.documentElement.dataset.theme === 'light' ? 'light' : 'dark';
  document.querySelectorAll<HTMLButtonElement>('.theme-opt[data-theme-opt]').forEach((opt) => {
    const ativo = opt.dataset.themeOpt === atual;
    opt.classList.toggle('theme-opt--active', ativo);
    opt.setAttribute('aria-checked', String(ativo));
  });
}

async function refreshDiscordClientSelector() {
  if (!discordClientSelect || !window.api.getDiscordClients) return;
  try {
    const { preferred, installed } = await window.api.getDiscordClients();
    discordClientSelect.innerHTML = '';
    const autoOpt = document.createElement('option');
    autoOpt.value = 'auto';
    autoOpt.textContent = 'Automático (ativo ou padrão)';
    discordClientSelect.appendChild(autoOpt);

    const seen = new Set<string>(['auto']);
    for (const item of installed) {
      if (seen.has(item.flavour)) continue;
      seen.add(item.flavour);
      const opt = document.createElement('option');
      opt.value = item.flavour;
      opt.textContent = item.label;
      discordClientSelect.appendChild(opt);
    }
    if (preferred && !seen.has(preferred)) {
      const missingOpt = document.createElement('option');
      missingOpt.value = preferred;
      missingOpt.textContent = `${preferred} (não encontrado)`;
      discordClientSelect.appendChild(missingOpt);
    }
    discordClientSelect.value = preferred || 'auto';
    if (discordClientHint) {
      discordClientHint.textContent = installed.length > 1
        ? `${installed.length} clientes detectados — apenas o escolhido será aberto.`
        : 'Abre apenas o cliente selecionado ao ativar o túnel.';
    }
  } catch {
    /* mantém opções atuais */
  }
}

discordClientSelect?.addEventListener('change', () => {
  const chosen = discordClientSelect.value || 'auto';
  void window.api.setDiscordClient(chosen).catch(async (err) => {
    await refreshDiscordClientSelector();
    alert(String(err));
  });
});

function openSettingsDialog() {
  if (!settingsDialog) return;
  syncThemeOptions();
  void refreshAutoFailover();
  void refreshProtonRoutePreference();
  void refreshDiscordClientSelector();
  void window.api.getCompactWindow().then((on) => { if (compactWindowToggle) compactWindowToggle.checked = on; }).catch(() => {});
  settingsDialog.hidden = false;
  settingsClose?.focus();
}

function closeSettingsDialog() {
  if (!settingsDialog) return;
  settingsDialog.hidden = true;
}

settingsBtn?.addEventListener('click', openSettingsDialog);
settingsBackdrop?.addEventListener('click', closeSettingsDialog);
settingsClose?.addEventListener('click', closeSettingsDialog);

const guideDialog = document.getElementById('guideDialog') as HTMLElement | null;
const guideClose = document.getElementById('guideClose') as HTMLButtonElement | null;
document.getElementById('guideBtn')?.addEventListener('click', () => {
  if (!guideDialog) return;
  guideDialog.hidden = false;
  guideClose?.focus();
});
document.getElementById('guideBackdrop')?.addEventListener('click', () => { if (guideDialog) guideDialog.hidden = true; });
guideClose?.addEventListener('click', () => { if (guideDialog) guideDialog.hidden = true; });

document.querySelectorAll<HTMLButtonElement>('.theme-opt[data-theme-opt]').forEach((opt) => {
  opt.addEventListener('click', () => {
    applyTheme(opt.dataset.themeOpt === 'light' ? 'light' : 'dark');
    syncThemeOptions();
  });
});

// ---------------------------------------------------------------------------

// O warning do bypass ativo faz o conteudo crescer; a janela e fixa, entao reportamos a altura
// necessaria para o main process redimensionar e nada ficar cortado.
let fitWindowScheduled = false;
function fitWindowToContent() {
  // Rajadas de chamadas (fim de progresso, troca de estado, abertura de dialogo)
  // nao podem empilhar varios rAF duplos: um agendamento pendente ja mede a
  // altura final depois do layout.
  if (fitWindowScheduled) return;
  fitWindowScheduled = true;
  // Espera o layout apos hidden/details: sem rAF a medicao ainda ve a altura antiga
  // (Personalizado expandia e a janela nunca encolhia ao voltar para Tor/Gratuitas).
  requestAnimationFrame(() => {
    requestAnimationFrame(() => {
      fitWindowScheduled = false;
      const container = document.querySelector('.container') as HTMLElement | null;
      if (!container) return;
      const height = Math.ceil(container.getBoundingClientRect().height + 1);
      window.api.resizeWindow(height);
    });
  });
}

async function updateStatus() {
  try {
    const status = await window.api.getStatus();
    currentState = status;
    
    statusIndicator.className = 'status-indicator';
    statusTag.className = 'status-tag';
    toggleBtn.classList.remove('loading', 'deactivate');
    toggleBtn.title = '';

    if (status === 'ACTIVE') {
      statusText.innerText = 'PhoenixLiveBypass está Ativo';
      statusTag.textContent = 'Ativo';
      statusTag.classList.add('tag--ok');
      btnText.innerText = 'Desativar Bypass';
      toggleBtn.classList.add('deactivate');
      toggleBtn.disabled = false;
      statusCard.hidden = true;
    } else if (status === 'CONNECTING') {
      statusText.innerText = 'Iniciando a conexão do Discord…';
      statusTag.textContent = 'Iniciando';
      statusTag.classList.add('tag--warn');
      toggleBtn.disabled = true;
      btnText.innerText = 'Iniciando túnel…';
      statusCard.hidden = false;
    } else if (status === 'NOT_FOUND') {
      statusText.innerText = 'Discord não encontrado';
      statusTag.textContent = 'Ausente';
      statusTag.classList.add('tag--danger');
      toggleBtn.disabled = true;
      btnText.innerText = 'Não Disponível';
      statusCard.hidden = false;
    } else {
      if (!hasSelectedConf) {
        toggleBtn.disabled = true;
        toggleBtn.title = currentVpnMode === 'proton'
          ? 'Conecte sua conta ProtonVPN para ativar'
          : 'Importe uma configuração WireGuard (.conf) para ativar';
        btnText.innerText = 'Selecione uma Configuração';
        statusText.innerText = currentVpnMode === 'proton'
          ? 'Conecte sua conta ProtonVPN abaixo para ativar'
          : 'Importe uma configuração WireGuard (.conf) abaixo para ativar';
        statusTag.textContent = 'Configuração necessária';
        statusTag.classList.add('tag--warn');
        statusCard.hidden = false;
      } else {
        toggleBtn.disabled = false;
        btnText.innerText = 'Ativar Bypass';
        statusText.innerText = 'Discord pronto para execução';
        statusTag.textContent = 'Pronto';
        statusTag.classList.add('tag--ok');
        statusCard.hidden = true;
      }
    }
  } catch (err) {
    console.error(err);
    statusText.innerText = 'Erro ao buscar status';
    statusTag.textContent = 'Erro';
    statusTag.classList.add('tag--danger');
    statusCard.hidden = false;
  }
  if (restoreInternetBtn) {
    restoreInternetBtn.hidden = currentState === 'ACTIVE';
  }
  if (restartBypassBtn) restartBypassBtn.hidden = currentState !== 'ACTIVE';
  if (protonOptimizationInFlight || protonManualSelectionInFlight) {
    toggleBtn.disabled = true;
    toggleBtn.title = protonOptimizationInFlight ? 'Otimização de rota em andamento' : 'Aplicando a rota escolhida';
  }
  // Depois de mudar o estado, ajusta a janela ao novo tamanho do conteudo.
  fitWindowToContent();
}

toggleBtn.addEventListener('click', async () => {
  if (protonOptimizationInFlight || protonManualSelectionInFlight) return;
  toggleBtn.disabled = true;
  toggleBtn.classList.add('loading');

  try {
    if (currentState === 'ACTIVE') {
      try {
        await window.api.deactivate();
      } catch (err) {
        updateStatus();
        throw err;
      }
    } else {
      if (!hasSelectedConf) {
        const msg = currentVpnMode === 'proton'
          ? 'Por favor, conecte sua conta ProtonVPN antes de ativar.'
          : 'Por favor, importe uma configuração WireGuard (.conf) antes de ativar.';
        alert(msg);
        toggleBtn.disabled = true;
        return;
      }
      try {
        await window.api.activate();
      } catch (err) {
        throw err;
      }
    }
  } catch (err) {
    alert('Erro: ' + err);
  }

  await updateStatus();
});

restoreInternetBtn?.addEventListener('click', async () => {
  if (protonOptimizationInFlight || protonManualSelectionInFlight) return;
  restoreInternetBtn.disabled = true;
  const original = restoreInternetBtn.textContent;
  restoreInternetBtn.textContent = 'Restaurando internet…';
  try {
    const result = await window.api.restoreInternet();
    if (!result.ok) {
      const detalhe = result.error || 'verifique o DNS e tente novamente';
      throw new Error(detalhe);
    }
    alert('Internet restaurada. Se o Discord estava aberto, saia e entre novamente na call.');
    await updateStatus();
  } catch (err) {
    alert('Não foi possível restaurar a internet: ' + (err instanceof Error ? err.message : String(err)));
  } finally {
    restoreInternetBtn.textContent = original || 'Restaurar internet';
    restoreInternetBtn.disabled = false;
  }
});

// Botao temporariamente ocupado: mostra o progresso e devolve o texto original no fim.
async function runQuickAction(btn: HTMLButtonElement, busyText: string, action: () => Promise<string | null>) {
  if (btn.disabled) return;
  const original = btn.textContent;
  btn.disabled = true;
  btn.textContent = busyText;
  try {
    const done = await action();
    if (done) {
      btn.textContent = done;
      await new Promise((r) => setTimeout(r, 2500));
    }
  } catch (err) {
    alert(err instanceof Error ? err.message : String(err));
  } finally {
    btn.textContent = original;
    btn.disabled = false;
  }
}

restartBypassBtn?.addEventListener('click', () => {
  if (protonOptimizationInFlight || protonManualSelectionInFlight) return;
  void runQuickAction(restartBypassBtn, 'Reiniciando…', async () => {
    const result = await window.api.restartBypass();
    await updateStatus();
    if (!result.ok) throw new Error('Não foi possível reiniciar o bypass: ' + (result.error || 'erro desconhecido'));
    return 'Reiniciado';
  });
});

// Janela compacta: o main troca a largura e trava (ou destrava) o tamanho; a altura segue o conteudo.
compactWindowToggle?.addEventListener('change', async () => {
  if (!compactWindowToggle) return;
  try {
    await window.api.setCompactWindow(compactWindowToggle.checked);
    fitWindowToContent();
  } catch {
    compactWindowToggle.checked = !compactWindowToggle.checked;
  }
});

// Inicialização
initTheme();
refreshVersion();
initVpnSection().then(() => updateStatus());
refreshStartup();
fitWindowToContent();

async function refreshVersion() {
  try {
    const ver = await window.api.getVersion();
    if (appVersionEl && ver) {
      appVersionEl.textContent = `v${ver}`;
    }
  } catch (err) {
    console.error(err);
  }
}

async function refreshStartup() {
  try {
    startupToggle.checked = await window.api.getStartup();
  } catch (err) {
    console.error(err);
  }
}


async function refreshAutoFailover() {
  try {
    const settings = await window.api.getProtonSettings();
    if (autoFailoverToggle) autoFailoverToggle.checked = settings.autoFailover !== false;
    if (avoidFreeMexicoToggle) avoidFreeMexicoToggle.checked = settings.avoidFreeMexico === true;
  } catch (err) {
    console.error(err);
  }
}

// ---------------------------------------------------------------------------
// Configuração WireGuard & ProtonVPN (Per-App VPN)
// ---------------------------------------------------------------------------
const tabProton = document.getElementById('tabProton') as HTMLButtonElement | null;
const tabCustom = document.getElementById('tabCustom') as HTMLButtonElement | null;
const panelProton = document.getElementById('panelProton') as HTMLElement | null;
const panelCustom = document.getElementById('panelCustom') as HTMLElement | null;

const protonAuthForm = document.getElementById('protonAuthForm') as HTMLElement | null;
const protonConnectedView = document.getElementById('protonConnectedView') as HTMLElement | null;
const protonUsername = document.getElementById('protonUsername') as HTMLInputElement | null;
const protonPassword = document.getElementById('protonPassword') as HTMLInputElement | null;
const protonPasswordToggle = document.getElementById('protonPasswordToggle') as HTMLButtonElement | null;
const protonPasswordShowIcon = document.getElementById('protonPasswordShowIcon') as SVGElement | null;
const protonPasswordHideIcon = document.getElementById('protonPasswordHideIcon') as SVGElement | null;
const proton2FA = document.getElementById('proton2FA') as HTMLInputElement | null;
const proton2FADialog = document.getElementById('proton2FADialog') as HTMLElement | null;
const proton2FABackdrop = document.getElementById('proton2FABackdrop') as HTMLElement | null;
const proton2FACloseBtn = document.getElementById('proton2FACloseBtn') as HTMLButtonElement | null;
const proton2FACancelBtn = document.getElementById('proton2FACancelBtn') as HTMLButtonElement | null;
const proton2FAConfirmBtn = document.getElementById('proton2FAConfirmBtn') as HTMLButtonElement | null;
const protonLoginBtn = document.getElementById('protonLoginBtn') as HTMLButtonElement | null;
const protonLoginBtnText = document.getElementById('protonLoginBtnText') as HTMLElement | null;
const protonLoginSpinner = document.getElementById('protonLoginSpinner') as HTMLElement | null;
let protonLoginInFlight = false;

const protonUserDisplay = document.getElementById('protonUserDisplay') as HTMLElement | null;
const protonDot = document.getElementById('protonDot') as HTMLElement | null;
const protonPlanStatus = document.getElementById('protonPlanStatus') as HTMLElement | null;
const protonPlanRefreshBtn = document.getElementById('protonPlanRefreshBtn') as HTMLButtonElement | null;
const protonLogoutBtn = document.getElementById('protonLogoutBtn') as HTMLButtonElement | null;
const protonCountrySelectRoot = document.getElementById('protonCountrySelect');
const protonCountrySelect = protonCountrySelectRoot
  ? new ProtonRouteSelect(protonCountrySelectRoot, () => fitWindowToContent())
  : null;
const protonOptimizeBtn = document.getElementById('protonOptimizeBtn') as HTMLButtonElement | null;
const protonOptimizeBtnText = document.getElementById('protonOptimizeBtnText') as HTMLElement | null;

const protonFeedback = document.getElementById('protonFeedback') as HTMLElement | null;
const protonMeasurementDialog = document.getElementById('protonMeasurementDialog') as HTMLDialogElement | null;
const protonMeasurement = document.getElementById('protonMeasurement') as HTMLElement | null;
const protonMeasurementTitle = document.getElementById('protonMeasurementTitle') as HTMLElement | null;
const protonMeasurementProgress = document.getElementById('protonMeasurementProgress') as HTMLElement | null;
const protonMeasurementCount = document.getElementById('protonMeasurementCount') as HTMLElement | null;
const protonMeasurementList = document.getElementById('protonMeasurementList') as HTMLElement | null;
const protonMeasurementActions = document.getElementById('protonMeasurementActions') as HTMLElement | null;
const protonCancelMeasurementBtn = document.getElementById('protonCancelMeasurementBtn') as HTMLButtonElement | null;
const protonRetryMeasurementBtn = document.getElementById('protonRetryMeasurementBtn') as HTMLButtonElement | null;
const protonCloseMeasurementBtn = document.getElementById('protonCloseMeasurementBtn') as HTMLButtonElement | null;

let currentVpnMode: 'proton' | 'custom' = 'proton';
let isProtonAuthenticated = false;
/** Perfil Proton no disco (username + wireguard.conf): o que a ativacao consome. */
let protonProfileReady = false;
const PROTON_SESSION_RETRY_MS = 20_000;
let protonSessionRetryTimer: ReturnType<typeof setTimeout> | null = null;
let protonStateGeneration = 0;
let protonOptimizationInFlight = false;
let protonOptimizationRequestId = '';
let protonRouteDiscoveryInFlight = false;
let protonRouteDiscoveryRequestId = '';
let protonRouteDiscoveryRetryPending = false;
let protonRouteDiscoveryAfterOptimizationPending = false;
let protonRouteDiscoveryMeasurePingPending = false;
let protonRoutePingFallbackFeedbackShown = false;
let protonManualMeasurementId = '';
type ProtonSelectedRoute = { server: string; pingMs?: number };
let protonSelectedRoute: ProtonSelectedRoute | null = null;
type ProtonRoutePreference = 'auto' | 'manual';
let protonRoutePreference: ProtonRoutePreference = 'auto';
let protonRememberedManualRoute: { server: string; pingMs?: number } | null = null;
let protonManualSelectionInFlight = false;
const protonMeasurementRows = new Map<string, HTMLElement>();
const protonOptimizeIcon = protonOptimizeBtn?.querySelector<SVGElement>('.icon-refresh') ?? null;
const protonOptimizeMotion = gsap.matchMedia();
let protonOptimizeLoading = false;
let protonOptimizeLoadingTween: gsap.core.Tween | null = null;
let protonManualCandidates = new Map<string, ManualRouteCandidate>();
let protonRouteCatalogCandidates = new Map<string, ManualRouteCandidate>();
let protonMeasurementDialogLastFocus: HTMLElement | null = null;


function formatProtonServerName(value?: string): string {
  const raw = typeof value === 'string' ? value.trim() : '';
  if (!raw) return '';

  // A API pode devolver nomes regionais como US-NY#189. Para a leitura rápida
  // na tela, mantemos somente o código do país e o número do servidor.
  const match = raw.match(/^([A-Za-z]{2})(?:-[^#\s]+)?#(\d+)$/);
  return match ? `${match[1].toUpperCase()}#${match[2]}` : raw;
}

function protonServerCountry(value?: string): string {
  const normalized = formatProtonServerName(value);
  return normalized.match(/^([A-Z]{2})#/)?.[1] ?? '';
}
const PROTON_ROUTE_OPTION_PREFIX = 'route:';


function protonRouteOptionValue(server: string): string {
  return `${PROTON_ROUTE_OPTION_PREFIX}${server}`;
}

function protonRouteFromOptionValue(value: string): string | undefined {
  return value.startsWith(PROTON_ROUTE_OPTION_PREFIX)
    ? value.slice(PROTON_ROUTE_OPTION_PREFIX.length)
    : undefined;
}

function mergedProtonManualCandidates(): Map<string, ManualRouteCandidate> {
  const merged = new Map(protonRouteCatalogCandidates);
  for (const [server, measured] of protonManualCandidates) {
    const catalog = merged.get(server);
    merged.set(server, catalog ? { ...catalog, ...measured } : measured);
  }
  return merged;
}

function shouldMeasurePingForCurrentProtonRoutes(): boolean {
  const hasSelectableCandidate = [...mergedProtonManualCandidates().values()]
    .some(isManualRouteSelectable);
  return shouldMeasurePingForRouteDiscovery(protonRoutePreference, hasSelectableCandidate);
}

function clearProtonRoutePingFallbackFeedback(): void {
  if (!protonRoutePingFallbackFeedbackShown) return;
  protonRoutePingFallbackFeedbackShown = false;
  setProtonFeedback('');
}

function renderProtonMeasuredRouteOptions() {
  if (!protonCountrySelect) return;

  const candidates = sortManualRouteCandidates(mergedProtonManualCandidates().values())
    .filter(isManualRouteSelectable);
  const recommendedServer = recommendManualRoute(candidates);
  const orderedCandidates = recommendedServer
    ? [
      ...candidates.filter((candidate) => candidate.server === recommendedServer),
      ...candidates.filter((candidate) => candidate.server !== recommendedServer),
    ]
    : candidates;
  const routes: ProtonRouteOption[] = orderedCandidates.map((candidate) => ({
    value: protonRouteOptionValue(candidate.server),
    label: formatProtonServerName(candidate.server),
    description: 'Rota medida · ping verificado',
    countryCode: candidate.country
      || protonServerCountry(candidate.server),
    pingMs: candidate.pingMs,
    recommended: candidate.server === recommendedServer,
  }));
  const selectedServer = protonSelectedRoute?.server || '';
  const selectedPing = protonSelectedRoute?.pingMs;
  const selectedRouteHasPing = Number.isFinite(selectedPing) && selectedPing! > 0 && selectedPing! < 999;
  if (
    protonSelectedRoute
    && selectedRouteHasPing
    && !candidates.some((candidate) => candidate.server === selectedServer)
  ) {
    routes.push({
      value: protonRouteOptionValue(selectedServer),
      label: formatProtonServerName(selectedServer),
      description: protonRoutePreference === 'manual'
        && protonRememberedManualRoute?.server === selectedServer
        ? 'Rota manual salva · execute uma nova medição para trocar'
        : 'Rota escolhida automaticamente · use Otimizar rota para trocar',
      countryCode: protonServerCountry(selectedServer),
      pingMs: protonSelectedRoute.pingMs,
      disabled: true,
    });
  }
  protonCountrySelect.setMeasuredRoutes(routes);
  const selectedRoute = selectedServer
    && routes.some((route) => route.value === protonRouteOptionValue(selectedServer))
    ? protonRouteOptionValue(selectedServer)
    : '';
  protonCountrySelect.setValue(selectedRoute);
}

function clearProtonManualMeasurement() {
  protonManualMeasurementId = '';
  protonManualCandidates = new Map();
  clearProtonRoutePingFallbackFeedback();
}

function clearProtonMeasuredRoutes() {
  protonRouteCatalogCandidates = new Map();
  renderProtonMeasuredRouteOptions();
}

function protonMeasurementDialogIsOpen(): boolean {
  return protonMeasurementDialog?.open === true || protonMeasurement?.hidden === false;
}

function flushProtonRouteDiscovery(): void {
  if (
    (!protonRouteDiscoveryAfterOptimizationPending && !protonRouteDiscoveryRetryPending)
    || protonRouteDiscoveryInFlight
    || protonOptimizationInFlight
    || protonManualSelectionInFlight
    || protonMeasurementDialogIsOpen()
    || !isProtonAuthenticated
  ) return;
  const measurePing = protonRouteDiscoveryMeasurePingPending;
  protonRouteDiscoveryAfterOptimizationPending = false;
  protonRouteDiscoveryRetryPending = false;
  protonRouteDiscoveryMeasurePingPending = false;
  void discoverProtonRoutesInBackground(measurePing);
}

function queueProtonRouteDiscoveryAfterOptimization(measurePing = false): void {
  protonRouteDiscoveryAfterOptimizationPending = true;
  protonRouteDiscoveryMeasurePingPending = protonRouteDiscoveryMeasurePingPending || measurePing;
  flushProtonRouteDiscovery();
}



function updateProtonCountryFlag(element: HTMLElement | null, server?: string) {
  if (!element) return;
  element.innerHTML = server ? renderProtonCountryFlag(protonServerCountry(server)) : '';
}

function renderMeasurementList() {
  if (!protonMeasurementList) return;
  for (const row of protonMeasurementRows.values()) protonMeasurementList.appendChild(row);
}


function setManualSelectionBusy(busy: boolean) {
  protonManualSelectionInFlight = busy;
  const routeBusy = busy || protonRouteDiscoveryInFlight;
  protonCountrySelect?.setDisabled(routeBusy || protonOptimizationInFlight);
  if (protonRetryMeasurementBtn) protonRetryMeasurementBtn.disabled = routeBusy;
  if (protonCloseMeasurementBtn) protonCloseMeasurementBtn.disabled = busy;
  if (protonOptimizeBtn) protonOptimizeBtn.disabled = busy || protonOptimizationInFlight || protonRouteDiscoveryInFlight;
  toggleBtn.disabled = busy || protonOptimizationInFlight;
  if (restoreInternetBtn) restoreInternetBtn.disabled = busy;
}




async function selectManualProtonRoute(server: string, previousSelection?: string) {
  if (protonManualSelectionInFlight || protonRouteDiscoveryInFlight || !protonManualMeasurementId || !server) return;
  const candidate = mergedProtonManualCandidates().get(server);
  if (!candidate || !isManualRouteActionable(candidate)) return;
  const restoreSelection = previousSelection
    ?? (protonSelectedRoute ? protonRouteOptionValue(protonSelectedRoute.server) : '');
  setManualSelectionBusy(true);
  setProtonFeedback('Validando a rota escolhida e preparando o WireGuard…', 'busy');
  try {
    const result = await window.api.selectProtonRoute(server);
    if (!result.success) {
      protonCountrySelect?.setValue(restoreSelection);
      const errorMessage = result.error || 'A rota foi reprovada. Escolha outra rota disponível.';
      if (/medição expirou|conta Proton mudou|preferências Proton mudaram/i.test(errorMessage)) {
        clearProtonManualMeasurement();
        clearProtonMeasuredRoutes();
      }
      setProtonFeedback(errorMessage, 'err');
      return;
    }
    const selectedServer = result.server || server;
    const selectedServerName = formatProtonServerName(selectedServer);
    const selectedPing = Number.isFinite(result.pingMs) && result.pingMs! > 0 ? result.pingMs : candidate.pingMs;
    protonRoutePreference = 'manual';
    syncProtonRoutePreferenceUi(protonRoutePreference);
    protonSelectedRoute = { server: selectedServer, pingMs: selectedPing };
    protonRememberedManualRoute = {
      server: selectedServer,
      pingMs: selectedPing,
    };
    renderProtonMeasuredRouteOptions();
    await refreshProtonState();
    protonSelectedRoute = { server: selectedServer, pingMs: selectedPing };
    renderProtonMeasuredRouteOptions();
    await atualizarStatusWgConf();
    await updateStatus();
    closeProtonMeasurementDialog();
    setProtonFeedback(
      currentState === 'ACTIVE'
        ? `Rota ${selectedServerName} aplicada!`
        : `Rota ${selectedServerName} selecionada! Ative o Bypass para usá-la.`,
      'ok',
    );
  } catch (error) {
    protonCountrySelect?.setValue(restoreSelection);
    setProtonFeedback((error as Error)?.message || String(error), 'err');
  } finally {
    setManualSelectionBusy(false);
    await updateStatus();
    flushProtonRouteDiscovery();
  }
}

function updateMeasurementProgress(event: ProtonOptimizationProgress) {
  if (!protonMeasurement || event.requestId !== protonOptimizationRequestId) return;
  protonManualCandidates = reduceManualRouteEvent(protonManualCandidates, event);
  const total = Math.max(0, event.total || 0);
  const tested = Math.min(total, Math.max(0, event.tested || 0));
  const progress = protonMeasurement.querySelector('.proton-progress');
  progress?.setAttribute('aria-valuemax', String(total));
  progress?.setAttribute('aria-valuenow', String(tested));
  if (protonMeasurementProgress) protonMeasurementProgress.style.width = total ? `${(tested / total) * 100}%` : '0%';
  if (protonMeasurementCount) protonMeasurementCount.textContent = `${tested} de ${total} rotas medidas · faltam ${total - tested}`;
  if (protonMeasurementTitle) protonMeasurementTitle.textContent = 'Medindo o ping das rotas elegíveis';
  if (!event.server) return;

  protonMeasurementList?.querySelectorAll('.proton-measurement__skeleton').forEach((node) => node.remove());
  let row = protonMeasurementRows.get(event.server);
  if (!row) {
    row = document.createElement('div');
    row.className = 'proton-measurement__server';
    row.innerHTML = '<span class="proton-measurement__server-main"><span class="proton-country-flag proton-measurement__server-flag" aria-hidden="true"></span><span class="proton-measurement__server-name"></span></span><span class="proton-measurement__status"></span><span class="proton-measurement__metrics"></span>';
    protonMeasurementRows.set(event.server, row);
    renderMeasurementList();
  }
  const ok = event.status === 'success';
  const set = (selector: string, text: string) => {
    const el = row.querySelector(selector);
    if (el) el.textContent = text;
  };
  set('.proton-measurement__server-name', formatProtonServerName(event.server));
  set('.proton-measurement__status', ok ? 'Ping medido' : 'Sem resposta');
  set('.proton-measurement__metrics', ok ? `${event.pingMs} ms · ${event.load}% de uso` : 'Sem resposta ao ping');
  updateProtonCountryFlag(row.querySelector('.proton-measurement__server-flag'), event.server);
  row.classList.toggle('is-success', ok);
  row.classList.toggle('is-failed', !ok);
}

function setMeasurementVisible(visible: boolean) {
  if (protonMeasurement) protonMeasurement.hidden = !visible;
  if (visible) fitWindowToContent();
}

function openProtonMeasurementDialog() {
  if (!protonMeasurementDialog) {
    setMeasurementVisible(true);
    return;
  }

  if (!protonMeasurementDialog.open) {
    protonMeasurementDialogLastFocus = document.activeElement instanceof HTMLElement
      ? document.activeElement
      : protonOptimizeBtn;
    if (typeof protonMeasurementDialog.showModal === 'function') {
      protonMeasurementDialog.showModal();
    } else {
      protonMeasurementDialog.setAttribute('open', '');
    }
  }

  setMeasurementVisible(true);
  protonCancelMeasurementBtn?.focus();
  requestAnimationFrame(() => protonCancelMeasurementBtn?.focus());
}

function closeProtonMeasurementDialog(restoreFocus = true) {
  setMeasurementVisible(false);
  if (protonMeasurementDialog) {
    if (protonMeasurementDialog.open && typeof protonMeasurementDialog.close === 'function') {
      protonMeasurementDialog.close();
    } else {
      protonMeasurementDialog.removeAttribute('open');
    }
  }
  const focusTarget = protonMeasurementDialogLastFocus ?? protonOptimizeBtn;
  protonMeasurementDialogLastFocus = null;
  if (restoreFocus) {
    focusTarget?.focus();
    requestAnimationFrame(() => focusTarget?.focus());
  }
  fitWindowToContent();
  flushProtonRouteDiscovery();
}


window.api.onProtonOptimizationProgress(updateMeasurementProgress);

protonPasswordToggle?.addEventListener('click', () => {
  if (!protonPassword) return;

  const visible = protonPassword.type === 'password';
  protonPassword.type = visible ? 'text' : 'password';
  protonPasswordToggle.setAttribute('aria-pressed', String(visible));
  protonPasswordToggle.setAttribute('aria-label', visible ? 'Ocultar senha' : 'Mostrar senha');
  protonPasswordToggle.title = visible ? 'Ocultar senha' : 'Mostrar senha';
  if (protonPasswordShowIcon) {
    protonPasswordShowIcon.toggleAttribute('hidden', visible);
  }
  if (protonPasswordHideIcon) {
    protonPasswordHideIcon.toggleAttribute('hidden', !visible);
  }
  protonPassword.focus();
});

function setProtonFeedback(msg: string, type?: 'ok' | 'err' | 'busy') {
  if (!protonFeedback) return;
  if (!msg) {
    protonFeedback.hidden = true;
    protonFeedback.textContent = '';
    protonFeedback.className = 'proton-feedback';
    fitWindowToContent();
    return;
  }
  protonFeedback.hidden = false;
  protonFeedback.className = 'proton-feedback' + (type ? ` proton-feedback--${type}` : '');
  protonFeedback.textContent = msg;
  fitWindowToContent();
}

let proton2FALastFocus: HTMLElement | null = null;

function closeProton2FADialog(restoreFocus = true) {
  if (!proton2FADialog) return;
  proton2FADialog.hidden = true;
  if (restoreFocus) (proton2FALastFocus ?? protonLoginBtn)?.focus();
  proton2FALastFocus = null;
  fitWindowToContent();
}

function openProton2FADialog() {
  if (!proton2FADialog) return;
  proton2FALastFocus = document.activeElement instanceof HTMLElement ? document.activeElement : protonLoginBtn;
  proton2FADialog.hidden = false;
  requestAnimationFrame(() => proton2FA?.focus());
  fitWindowToContent();
}

proton2FABackdrop?.addEventListener('click', () => closeProton2FADialog());
proton2FACloseBtn?.addEventListener('click', () => closeProton2FADialog());
proton2FACancelBtn?.addEventListener('click', () => closeProton2FADialog());
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && proton2FADialog && !proton2FADialog.hidden) {
    event.preventDefault();
    closeProton2FADialog();
  }
});

function protonNeeds2FA(error?: string): boolean {
  return !!error && /2FA_REQUIRED|2FA|two.?factor/i.test(error);
}

function protonLoginMessage(res: { code?: string; message?: string; error?: string }): string {
  if (res.message) return res.message;
  switch (res.code) {
    case 'INVALID_CREDENTIALS': return 'Usuário ou senha incorretos. Confira os dados e tente novamente.';
    case 'INVALID_SESSION': return 'A sessão Proton salva foi corrompida ou expirou. Faça login novamente na sua conta ProtonVPN.';
    case 'TWO_FACTOR_REQUIRED': return 'Esta conta exige autenticação em duas etapas. Digite o código do aplicativo autenticador.';
    case 'TWO_FACTOR_INVALID': return 'O código 2FA está incorreto ou expirou. Gere um novo código e tente novamente.';
    case 'CAPTCHA_REQUIRED': return 'O Proton solicitou uma verificação de segurança, mas não forneceu um desafio válido.';
    case 'CAPTCHA_INVALID': return 'A verificação de segurança expirou ou foi recusada. Tente fazer login novamente.';
    case 'CAPTCHA_CANCELLED': return 'Verificação cancelada. Tente fazer login novamente quando estiver pronto.';
    case 'NETWORK_ERROR': return 'Não foi possível conectar aos servidores ProtonVPN. Verifique sua internet e tente novamente.';
    case 'TIMEOUT': return 'O ProtonVPN demorou demais para responder. Tente novamente em alguns instantes.';
    case 'SESSION_PERSISTENCE': return 'Login concluído, mas a sessão não pôde ser salva neste computador. Verifique as permissões da pasta de dados.';
    case 'APP_VERSION_UNSUPPORTED': return 'A Proton deixou de aceitar esta versão do PhoenixLiveBypass. Atualize o PhoenixLiveBypass para continuar.';
    default: return 'Não foi possível concluir o login ProtonVPN. Tente novamente ou envie um relatório de diagnóstico.';
  }
}

type ProtonPlanView = {
  success: boolean;
  status: 'free' | 'premium' | 'unknown';
  planTitle?: string;
};

function setProtonPlanLoading() {
  if (protonPlanStatus) {
    protonPlanStatus.className = 'proton-plan-status proton-plan-status--loading';
    protonPlanStatus.textContent = 'Plano: verificando…';
  }
  if (protonPlanRefreshBtn) {
    protonPlanRefreshBtn.disabled = true;
    protonPlanRefreshBtn.textContent = 'Verificando…';
  }
}

function renderProtonPlan(plan: ProtonPlanView) {
  if (!protonPlanStatus || !protonPlanRefreshBtn) return;
  const status = plan.success && (plan.status === 'free' || plan.status === 'premium')
    ? plan.status
    : 'unknown';
  protonPlanStatus.className = `proton-plan-status proton-plan-status--${status}`;
  if (status === 'free') {
    protonPlanStatus.textContent = 'Plano: Proton VPN Free';
  } else if (status === 'premium') {
    const title = typeof plan.planTitle === 'string' && plan.planTitle.trim() ? plan.planTitle.trim() : 'Premium';
    protonPlanStatus.textContent = `Plano: ${title}`;
  } else {
    protonPlanStatus.textContent = 'Plano: não confirmado';
  }
  protonPlanRefreshBtn.disabled = false;
  protonPlanRefreshBtn.textContent = status === 'unknown' ? 'Tentar novamente' : 'Atualizar plano';
  protonPlanRefreshBtn.setAttribute(
    'aria-label',
    status === 'unknown' ? 'Tentar confirmar o plano Proton' : 'Atualizar o plano Proton',
  );
}

async function switchVpnMode(mode: 'proton' | 'custom') {
  if (protonOptimizationInFlight || protonRouteDiscoveryInFlight || protonManualSelectionInFlight) return;
  try {
    await window.api.setVpnMode(mode);
  } catch (err) {
    // O núcleo recusou (bypass ligado): a tela continua mostrando o modo que está valendo.
    alert(String(err));
    return;
  }
  currentVpnMode = mode;

  if (tabProton && tabCustom && panelProton && panelCustom) {
    const isProton = mode === 'proton';
    tabProton.classList.toggle('vpn-mode-tab--active', isProton);
    tabProton.setAttribute('aria-selected', String(isProton));
    tabCustom.classList.toggle('vpn-mode-tab--active', !isProton);
    tabCustom.setAttribute('aria-selected', String(!isProton));

    panelProton.hidden = !isProton;
    panelCustom.hidden = isProton;
  }

  if (mode === 'proton') {
    await refreshProtonState();
    if (isProtonAuthenticated) {
      void discoverProtonRoutesInBackground(shouldMeasurePingForCurrentProtonRoutes());
    }
  }
  await atualizarStatusWgConf();
  await updateStatus();
  fitWindowToContent();
}

const protonRoutePreferenceOptions = [protonRoutePreferenceAuto, protonRoutePreferenceManual]
  .filter((option): option is HTMLButtonElement => option !== null);

function syncProtonRoutePreferenceUi(preference: ProtonRoutePreference): void {
  protonRoutePreferenceOptions.forEach((option) => {
    const active = option.dataset.routePref === preference;
    option.classList.toggle('theme-opt--active', active);
    option.setAttribute('aria-checked', String(active));
    option.tabIndex = active ? 0 : -1;
  });
}

function setProtonRoutePreferenceFeedback(message = ''): void {
  if (!protonRoutePreferenceFeedback) return;
  protonRoutePreferenceFeedback.textContent = message;
  protonRoutePreferenceFeedback.hidden = !message;
}

function setProtonRoutePreferenceDisabled(disabled: boolean): void {
  protonRoutePreferenceOptions.forEach((option) => {
    option.disabled = disabled;
  });
}

async function refreshProtonRoutePreference(): Promise<void> {
  try {
    const settings = await window.api.getProtonSettings();
    const manualPreference = settings.routePreference === 'manual'
      || (settings.routePreference !== 'auto' && settings.lastServer?.manual === true);
    protonRoutePreference = manualPreference ? 'manual' : 'auto';
    syncProtonRoutePreferenceUi(protonRoutePreference);
    setProtonRoutePreferenceFeedback();
  } catch (err) {
    console.error('Falha ao sincronizar preferência de rota Proton:', err);
  }
}

async function handleProtonRoutePreferenceChange(next: ProtonRoutePreference): Promise<void> {
  if (next === protonRoutePreference) {
    syncProtonRoutePreferenceUi(protonRoutePreference);
    return;
  }
  const previous = protonRoutePreference;
  protonRoutePreference = next;
  syncProtonRoutePreferenceUi(next);
  setProtonRoutePreferenceDisabled(true);
  setProtonRoutePreferenceFeedback();
  try {
    const persisted = await window.api.setProtonSettings({ routePreference: next });
    if (persisted === false) throw new Error('A preferência não foi salva.');
    if (shouldDiscoverProtonRoutesAfterPreferenceChange(next, isProtonAuthenticated)) {
      renderProtonMeasuredRouteOptions();
      void discoverProtonRoutesInBackground(shouldMeasurePingForCurrentProtonRoutes());
    }
  } catch (err) {
    protonRoutePreference = previous;
    syncProtonRoutePreferenceUi(previous);
    setProtonRoutePreferenceFeedback('Não foi possível salvar essa preferência. A escolha anterior foi mantida.');
    console.error('Falha ao salvar preferência de rota Proton:', err);
  } finally {
    setProtonRoutePreferenceDisabled(false);
  }
}

// Pergunta unica na primeira abertura (modo Proton, sem preferencia nem rota lembradas). O
// main decide quando perguntar; aqui so exibimos e gravamos a resposta. "Decidir depois" e
// Esc tambem contam como respondida, para a pergunta nao voltar a cada abertura.
const routePromptDialog = document.getElementById('routePromptDialog') as HTMLElement | null;
const routePromptAuto = document.getElementById('routePromptAuto') as HTMLButtonElement | null;
const routePromptManual = document.getElementById('routePromptManual') as HTMLButtonElement | null;
const routePromptLater = document.getElementById('routePromptLater') as HTMLButtonElement | null;
let routePromptShown = false;
// Enquanto a pergunta esta aberta, a otimizacao automatica de abertura fica em espera: o padrao
// sem preferencia e "auto", e ela ja teria medido a rede antes de o usuario escolher "Manual".
let routePromptPending = false;

function openProtonRoutePrompt(): void {
  if (!routePromptDialog || routePromptShown) return;
  routePromptShown = true;
  routePromptPending = true;
  routePromptDialog.hidden = false;
  routePromptAuto?.focus();
}

async function answerProtonRoutePrompt(choice: ProtonRoutePreference | null): Promise<void> {
  if (!routePromptDialog || routePromptDialog.hidden) return;
  routePromptDialog.hidden = true;
  routePromptPending = false;
  try {
    if (choice === null) {
      await window.api.setProtonSettings({ routePreferencePrompted: true });
    } else if (choice === protonRoutePreference) {
      // O handler ignora escolha igual a atual (o padrao e "auto"), mas aqui ela precisa ser gravada.
      await window.api.setProtonSettings({ routePreference: choice });
    } else {
      await handleProtonRoutePreferenceChange(choice);
    }
  } catch (err) {
    console.error('Falha ao salvar a resposta da pergunta de rota:', err);
  }
  // Retoma o que a abertura adiou. Em "Manual" o handler acima ja descobre as rotas; em
  // "Automatica" e "Decidir depois" (que fica no padrao automatico) a otimizacao comeca agora.
  if (choice !== 'manual' && currentVpnMode === 'proton' && isProtonAuthenticated && shouldOptimizeProtonAutomatically()) {
    void optimizeProtonRoute(true);
  }
}

routePromptAuto?.addEventListener('click', () => void answerProtonRoutePrompt('auto'));
routePromptManual?.addEventListener('click', () => void answerProtonRoutePrompt('manual'));
routePromptLater?.addEventListener('click', () => void answerProtonRoutePrompt(null));
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && routePromptDialog && !routePromptDialog.hidden) void answerProtonRoutePrompt(null);
});

function routePreferenceFromOption(option: HTMLButtonElement): ProtonRoutePreference | undefined {
  return option.dataset.routePref === 'manual' ? 'manual'
    : option.dataset.routePref === 'auto' ? 'auto'
      : undefined;
}

protonRoutePreferenceOptions.forEach((option) => {
  option.addEventListener('click', () => {
    const preference = routePreferenceFromOption(option);
    if (preference) void handleProtonRoutePreferenceChange(preference);
  });
  option.addEventListener('keydown', (event) => {
    const currentIndex = protonRoutePreferenceOptions.indexOf(option);
    if (currentIndex < 0) return;
    let nextIndex = currentIndex;
    if (event.key === 'ArrowRight' || event.key === 'ArrowDown') nextIndex = (currentIndex + 1) % protonRoutePreferenceOptions.length;
    else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') nextIndex = (currentIndex - 1 + protonRoutePreferenceOptions.length) % protonRoutePreferenceOptions.length;
    else if (event.key === 'Home') nextIndex = 0;
    else if (event.key === 'End') nextIndex = protonRoutePreferenceOptions.length - 1;
    else return;
    event.preventDefault();
    const nextOption = protonRoutePreferenceOptions[nextIndex];
    const preference = routePreferenceFromOption(nextOption);
    nextOption.focus();
    if (preference) void handleProtonRoutePreferenceChange(preference);
  });
});

tabProton?.addEventListener('click', () => switchVpnMode('proton'));
tabCustom?.addEventListener('click', () => switchVpnMode('custom'));
// Reconfere a sessao depois de uma verificacao que falhou por rede/helper: o estado
// "nao verificado" nao pode virar permanente no painel.
function clearProtonSessionRetry() {
  if (protonSessionRetryTimer === null) return;
  clearTimeout(protonSessionRetryTimer);
  protonSessionRetryTimer = null;
}

function scheduleProtonSessionRetry() {
  if (protonSessionRetryTimer !== null) return;
  protonSessionRetryTimer = setTimeout(() => {
    protonSessionRetryTimer = null;
    void refreshProtonState();
  }, PROTON_SESSION_RETRY_MS);
}

async function refreshProtonState() {
  const generation = ++protonStateGeneration;
  try {
    const s = await window.api.getProtonSettings();
    if (generation !== protonStateGeneration) return;
    const rememberedServer = typeof s.lastServer?.server === 'string' ? s.lastServer.server : '';
    const rememberedPing = Number(s.lastServer?.pingMs);
    const manualPreference = s.routePreference === 'manual'
      || (s.routePreference !== 'auto' && s.lastServer?.manual === true);
    protonRoutePreference = manualPreference ? 'manual' : 'auto';
    syncProtonRoutePreferenceUi(protonRoutePreference);
    if (s.routePreferencePrompt === true) openProtonRoutePrompt();
    protonRememberedManualRoute = manualPreference && rememberedServer
      ? { server: rememberedServer, pingMs: Number.isFinite(rememberedPing) && rememberedPing > 0 ? rememberedPing : undefined }
      : null;
    protonSelectedRoute = rememberedServer
      ? { server: rememberedServer, pingMs: Number.isFinite(rememberedPing) && rememberedPing > 0 ? rememberedPing : undefined }
      : null;
    if (autoFailoverToggle) autoFailoverToggle.checked = s.autoFailover !== false;
    if (avoidFreeMexicoToggle) avoidFreeMexicoToggle.checked = s.avoidFreeMexico === true;
    if (protonCountrySelect) renderProtonMeasuredRouteOptions();
    protonProfileReady = s.profileReady === true;

    if (s.username) {
      if (protonUsername) protonUsername.value = s.username;
      let verdict: ProtonSessionVerdict = 'unverified';
      try {
        const chk = await window.api.checkProtonSession();
        if (generation !== protonStateGeneration) return;
        verdict = decideProtonSession(chk);
        if (verdict === 'unverified') {
          // Verificacao indisponivel agora (rede/helper) ou versao do app recusada pela
          // Proton: a conta e o perfil seguem como estavam e o botao de ativar nao e
          // bloqueado por isso (#312/#316/#317).
          scheduleProtonSessionRetry();
          setProtonFeedback(protonSessionUnverifiedMessage(chk), 'busy');
        }
      } catch (error) {
        if (generation !== protonStateGeneration) return;
        console.error('Falha ao consultar a sessão Proton:', error);
        scheduleProtonSessionRetry();
        setProtonFeedback('Não consegui confirmar sua sessão Proton agora. Verificando de novo em instantes…', 'busy');
      }
      if (verdict === 'unverified') return;
      if (verdict === 'authenticated') {
        clearProtonSessionRetry();
        isProtonAuthenticated = true;
        if (protonAuthForm) protonAuthForm.hidden = true;
        if (protonConnectedView) protonConnectedView.hidden = false;
        if (protonUserDisplay) protonUserDisplay.textContent = `Conta: ${s.username}`;
        if (protonDot) protonDot.style.background = '#22c55e';
        setProtonPlanLoading();
        try {
          const plan = await window.api.getProtonPlan();
          if (generation !== protonStateGeneration) return;
          renderProtonPlan(plan);
        } catch {
          if (generation !== protonStateGeneration) return;
          renderProtonPlan({ success: false, status: 'unknown' });
        }

        return;
      }
    }
    clearProtonSessionRetry();
    syncProtonRoutePreferenceUi(protonRoutePreference);
    protonRememberedManualRoute = null;
    protonSelectedRoute = null;
    clearProtonManualMeasurement();
    clearProtonMeasuredRoutes();
    protonRouteDiscoveryAfterOptimizationPending = false;
    protonRouteDiscoveryMeasurePingPending = false;
    protonRouteDiscoveryRetryPending = false;
    isProtonAuthenticated = false;
    renderProtonPlan({ success: false, status: 'unknown' });
    if (protonAuthForm) protonAuthForm.hidden = false;
    if (protonConnectedView) protonConnectedView.hidden = true;
  } catch (err) {
    if (generation !== protonStateGeneration) return;
    // Nao consegui ler o estado Proton (IPC/settings): isso tambem nao e logout.
    // Mantem a ultima conta conhecida, avisa e tenta de novo em instantes.
    console.error('Falha ao verificar sessão Proton:', err);
    scheduleProtonSessionRetry();
    setProtonFeedback('Não consegui consultar sua conta Proton agora. Verificando de novo em instantes…', 'busy');
  }
}

function shouldOptimizeProtonAutomatically(): boolean {
  return protonRoutePreference === 'auto';
}

function applyProtonDiscoveredRoutes(routes: readonly ProtonRouteInfo[]): void {
  const candidates = new Map<string, ManualRouteCandidate>();
  for (const route of routes) {
    const server = typeof route.server === 'string' ? route.server.trim() : '';
    if (!server || server === protonSelectedRoute?.server) continue;
    const candidate: ManualRouteCandidate = {
      server,
      pingStatus: 'not-tested',
      preflightStatus: 'not-tested',
      speedStatus: 'not-tested',
    };
    if (typeof route.country === 'string' && route.country.trim()) candidate.country = route.country.trim();
    if (typeof route.city === 'string' && route.city.trim()) candidate.city = route.city.trim();
    if (typeof route.tier === 'string' && route.tier.trim()) candidate.tier = route.tier.trim();
    if (Number.isFinite(route.load) && route.load! >= 0 && route.load! <= 100) candidate.load = route.load;
    if (Number.isFinite(route.score) && route.score! >= 0) candidate.score = route.score;
    if (Number.isFinite(route.pingMs) && route.pingMs! > 0 && route.pingMs! < 999) {
      candidate.pingMs = route.pingMs;
      candidate.pingStatus = 'success';
    }
    candidates.set(server, candidate);
  }
  protonRouteCatalogCandidates = candidates;
  if ([...mergedProtonManualCandidates().values()].some(isManualRouteSelectable)) {
    clearProtonRoutePingFallbackFeedback();
  }
  renderProtonMeasuredRouteOptions();
}


async function discoverProtonRoutesInBackground(measurePing = false): Promise<void> {
  if (
    protonRouteDiscoveryInFlight
    || protonOptimizationInFlight
    || protonManualSelectionInFlight
    || !isProtonAuthenticated
  ) return;

  protonRouteDiscoveryAfterOptimizationPending = false;
  protonRouteDiscoveryRetryPending = false;
  protonRouteDiscoveryMeasurePingPending = false;
  const requestId = typeof crypto?.randomUUID === 'function'
    ? crypto.randomUUID()
    : `proton-discovery-${Date.now()}-${Math.random().toString(36).slice(2)}`;
  protonRouteDiscoveryInFlight = true;
  protonRouteDiscoveryRequestId = requestId;
  protonRouteCatalogCandidates = new Map();
  renderProtonMeasuredRouteOptions();
  protonCountrySelect?.setLoading(true);
  if (protonOptimizeBtn) protonOptimizeBtn.disabled = true;
  let pingMeasurementCompleted = false;

  try {
    const result = await window.api.discoverProtonRoutes(requestId);
    if (requestId !== protonRouteDiscoveryRequestId) return;
    if (result.success && result.measurementId && result.routes?.length) {
      protonManualMeasurementId = result.measurementId;
      applyProtonDiscoveredRoutes(result.routes);
      pingMeasurementCompleted = measurePing;
    } else {
      protonRouteDiscoveryRetryPending = /rota de boot ainda está sendo restaurada/i.test(result.error ?? '');
      protonRouteCatalogCandidates = new Map();
      renderProtonMeasuredRouteOptions();
    }
  } catch (error) {
    if (requestId !== protonRouteDiscoveryRequestId) return;
    protonRouteDiscoveryRetryPending = /rota de boot ainda está sendo restaurada/i.test(String(error));
    protonRouteCatalogCandidates = new Map();
    renderProtonMeasuredRouteOptions();
    console.error('Falha ao buscar o catálogo de rotas Proton:', error);
  } finally {
    if (requestId === protonRouteDiscoveryRequestId) {
      protonRouteDiscoveryInFlight = false;
      protonRouteDiscoveryRequestId = '';
      protonCountrySelect?.setLoading(false);
      renderProtonMeasuredRouteOptions();
      if (protonOptimizeBtn) {
        protonOptimizeBtn.disabled = protonManualSelectionInFlight || protonOptimizationInFlight;
      }
      if (pingMeasurementCompleted) {
        const hasSelectableCandidate = [...mergedProtonManualCandidates().values()]
          .some(isManualRouteSelectable);
        if (shouldShowProtonRoutePingFallbackFeedback(
          measurePing,
          hasSelectableCandidate,
          protonRoutePingFallbackFeedbackShown,
        )) {
          protonRoutePingFallbackFeedbackShown = true;
          setProtonFeedback(PROTON_ROUTE_PING_FALLBACK_FEEDBACK, 'err');
        }
      }
    }
  }
}

protonPlanRefreshBtn?.addEventListener('click', async () => {
  if (protonOptimizationInFlight || protonRouteDiscoveryInFlight || protonManualSelectionInFlight || !isProtonAuthenticated) return;
  setProtonPlanLoading();
  await refreshProtonState();
  if (isProtonAuthenticated) {
    void discoverProtonRoutesInBackground(shouldMeasurePingForCurrentProtonRoutes());
  }
});

async function submitProtonLogin() {
    if (protonLoginInFlight) return;
    const user = protonUsername?.value.trim() || '';
    const pass = protonPassword?.value || '';
    const twoFa = proton2FA?.value.trim() || undefined;

    if (!user) {
      setProtonFeedback('Informe o usuário Proton.', 'err');
      return;
    }
    if (!pass) {
      setProtonFeedback('Informe sua senha Proton.', 'err');
      return;
    }

    protonLoginInFlight = true;
    if (protonLoginBtn) protonLoginBtn.disabled = true;
    if (protonLoginSpinner) protonLoginSpinner.hidden = false;
    if (protonLoginBtnText) protonLoginBtnText.textContent = 'Conectando...';
    setProtonFeedback('Autenticando com ProtonVPN...', 'busy');

    try {
      const res = await window.api.loginProton({
        username: user,
        password: pass,
        twoFactorCode: twoFa,
      });

      if (res.success) {
        setProtonFeedback('Conectado com sucesso! Servidor rápido selecionado.', 'ok');
        if (protonPassword) protonPassword.value = '';
        if (proton2FA) proton2FA.value = '';
        closeProton2FADialog(false);
        await refreshProtonState();
        await atualizarStatusWgConf();
        await updateStatus();
        if (routePromptPending) {
          // Espera a resposta da pergunta de rota; answerProtonRoutePrompt retoma daqui.
        } else if (shouldOptimizeProtonAutomatically()) {
          void optimizeProtonRoute(true);
        } else {
          void discoverProtonRoutesInBackground(shouldMeasurePingForCurrentProtonRoutes());
        }
      } else {
        if (res.code === 'TWO_FACTOR_REQUIRED' || res.code === 'TWO_FACTOR_INVALID' || protonNeeds2FA(res.error)) {
          setProtonFeedback(
            twoFa ? 'Código 2FA inválido ou expirado. Tente novamente.' : 'Esta conta exige um código 2FA.',
            'err'
          );
          openProton2FADialog();
        } else {
          setProtonFeedback(protonLoginMessage(res), 'err');
        }
      }
    } catch (err) {
      setProtonFeedback((err as Error)?.message || String(err), 'err');
    } finally {
      protonLoginInFlight = false;
      if (protonLoginBtn) protonLoginBtn.disabled = false;
      if (protonLoginSpinner) protonLoginSpinner.hidden = true;
      if (protonLoginBtnText) protonLoginBtnText.textContent = 'Conectar conta Proton';
    }
}

protonLoginBtn?.addEventListener('click', () => void submitProtonLogin());
window.api.onProtonCaptchaStatus((status) => {
  if (!protonLoginInFlight) return;
  if (status === 'opening') setProtonFeedback('Resolva a verificação oficial da Proton na janela que abriu.', 'busy');
  else if (status === 'retrying') setProtonFeedback('O desafio expirou. Resolva o novo CAPTCHA para continuar.', 'busy');
  else if (status === 'verifying') setProtonFeedback('CAPTCHA concluído. Confirmando o login com a Proton...', 'busy');
});
proton2FAConfirmBtn?.addEventListener('click', () => {
  const code = proton2FA?.value.trim() || '';
  if (!code) {
    setProtonFeedback('Digite o código 2FA para continuar.', 'err');
    proton2FA?.focus();
    return;
  }
  closeProton2FADialog(false);
  void submitProtonLogin();
});

if (protonLogoutBtn) {
  protonLogoutBtn.addEventListener('click', async () => {
    if (protonOptimizationInFlight || protonRouteDiscoveryInFlight || protonManualSelectionInFlight) return;
    protonStateGeneration += 1;
    protonRoutePreference = 'auto';
    protonRememberedManualRoute = null;
    protonSelectedRoute = null;
    clearProtonManualMeasurement();
    clearProtonMeasuredRoutes();
    protonRouteDiscoveryAfterOptimizationPending = false;
    protonRouteDiscoveryMeasurePingPending = false;
    protonRouteDiscoveryRetryPending = false;
    await window.api.logoutProton();
    setProtonFeedback('');
    await refreshProtonState();
    await atualizarStatusWgConf();
    await updateStatus();
  });
}

async function handleProtonRouteChange(selectedValue: string) {
  if (protonOptimizationInFlight || protonRouteDiscoveryInFlight || protonManualSelectionInFlight) return;
  const server = protonRouteFromOptionValue(selectedValue);
  if (!server) return;
  if (!protonManualMeasurementId) {
    renderProtonMeasuredRouteOptions();
    setProtonFeedback('Execute uma nova medição para escolher uma rota manualmente.', 'err');
    return;
  }
  await selectManualProtonRoute(server);
}

protonCountrySelect?.setOnChange((selectedValue) => {
  void handleProtonRouteChange(selectedValue);
});

function startProtonOptimizeAnimation(): void {
  stopProtonOptimizeAnimation();
  protonOptimizeLoading = true;
  protonOptimizeMotion.add(
    { reduceMotion: '(prefers-reduced-motion: reduce)' },
    (context) => {
      if (!protonOptimizeLoading || context.conditions?.reduceMotion || !protonOptimizeIcon) return;
      protonOptimizeLoadingTween = gsap.to(protonOptimizeIcon, {
        rotation: 360,
        duration: 1.45,
        ease: 'none',
        repeat: -1,
        transformOrigin: '50% 50%',
      });
      return () => {
        protonOptimizeLoadingTween?.kill();
        protonOptimizeLoadingTween = null;
      };
    },
  );
}

function stopProtonOptimizeAnimation(): void {
  protonOptimizeLoading = false;
  protonOptimizeMotion.revert();
  protonOptimizeLoadingTween?.kill();
  protonOptimizeLoadingTween = null;
  if (protonOptimizeIcon) gsap.set(protonOptimizeIcon, { rotation: 0 });
}


async function optimizeProtonRoute(onStartup = false) {
  if (protonOptimizationInFlight || protonRouteDiscoveryInFlight || protonManualSelectionInFlight || !isProtonAuthenticated) return;
  startProtonOptimizeAnimation();

  protonOptimizationInFlight = true;
  clearProtonManualMeasurement();
  clearProtonMeasuredRoutes();
  protonRouteDiscoveryAfterOptimizationPending = false;
  protonRouteDiscoveryMeasurePingPending = false;
  let needsManualPingRecovery = false;
  protonOptimizationRequestId = typeof crypto?.randomUUID === 'function' ? crypto.randomUUID() : `proton-${Date.now()}-${Math.random().toString(36).slice(2)}`;
  protonMeasurementRows.clear();
  if (protonMeasurementTitle) protonMeasurementTitle.textContent = 'Encontrando uma rota para sua transmissão';
  if (protonMeasurementCount) protonMeasurementCount.textContent = 'Preparando servidores…';
  if (protonMeasurementList) {
    protonMeasurementList.innerHTML = '<div class="proton-measurement__skeleton"></div><div class="proton-measurement__skeleton"></div><div class="proton-measurement__skeleton"></div>';
  }
  if (protonMeasurementActions) protonMeasurementActions.hidden = true;
  if (protonCancelMeasurementBtn) protonCancelMeasurementBtn.hidden = false;
  if (protonCancelMeasurementBtn) protonCancelMeasurementBtn.disabled = false;
  if (protonCancelMeasurementBtn) protonCancelMeasurementBtn.textContent = 'Cancelar teste';
  if (protonCloseMeasurementBtn) protonCloseMeasurementBtn.hidden = true;
  // A otimização automática usa o mesmo diálogo da ação manual para que o
  // usuário veja a medição desde a abertura do programa.
  openProtonMeasurementDialog();
  if (tabProton) tabProton.disabled = true;
  if (tabCustom) tabCustom.disabled = true;
  protonCountrySelect?.setDisabled(true);
  if (protonLogoutBtn) protonLogoutBtn.disabled = true;
  toggleBtn.disabled = true;
  if (protonOptimizeBtn) protonOptimizeBtn.disabled = true;
  if (protonOptimizeBtnText) protonOptimizeBtnText.textContent = onStartup ? 'Otimizando...' : 'Medindo ping...';
  setProtonFeedback(
    onStartup ? 'Atualizando automaticamente a rota Proton...' : 'Medindo o ping dos servidores menos cheios. Leva poucos segundos.',
    'busy',
  );

  try {
    const res = await window.api.optimizeProtonRoute(protonOptimizationRequestId);

    if (res.success) {
      const selectedPing = Number.isFinite(res.pingMs) && res.pingMs! > 0 ? res.pingMs : undefined;
      if (res.server) protonSelectedRoute = { server: res.server, pingMs: selectedPing };
      if (onStartup) {
        protonRoutePreference = 'auto';
        syncProtonRoutePreferenceUi(protonRoutePreference);
        protonRememberedManualRoute = null;
      }
      protonManualMeasurementId = protonOptimizationRequestId;
      renderProtonMeasuredRouteOptions();
      const pingStr = protonMeasurementText(res);
      await refreshProtonState();
      await atualizarStatusWgConf();
      await updateStatus();
      closeProtonMeasurementDialog(!onStartup);
      // Otimizar so grava/prepara a configuracao WireGuard. Sem o bypass ativo, dizer
      // "conectado" sugere que o Discord ja esta passando pelo novo servidor.
      const rotaEmUso = currentState === 'ACTIVE';
      const selectedServerName = formatProtonServerName(res.server);
      setProtonFeedback(
        rotaEmUso
          ? `Rota ${selectedServerName} aplicada!${pingStr}`
          : `Rota ${selectedServerName} selecionada!${pingStr} Ative o Bypass para usá-la.`,
        'ok',
      );
    } else {
      if (protonMeasurementTitle) protonMeasurementTitle.textContent = res.cancelled ? 'Medição cancelada' : 'Não foi possível concluir a medição';
      if (protonMeasurementCount) protonMeasurementCount.textContent = res.cancelled ? 'O teste foi interrompido.' : 'As rotas não puderam ser medidas.';
      if (protonMeasurementActions) protonMeasurementActions.hidden = false;
      if (protonCancelMeasurementBtn) protonCancelMeasurementBtn.hidden = true;
      if (protonCloseMeasurementBtn) protonCloseMeasurementBtn.hidden = false;
      needsManualPingRecovery = ![...protonManualCandidates.values()].some(isManualRouteSelectable);
      protonManualMeasurementId = protonOptimizationRequestId;
      renderProtonMeasuredRouteOptions();
      setProtonFeedback(res.error || 'Falha ao buscar servidor.', 'err');
      await updateStatus();
    }
  } catch (err) {
    protonMeasurementList?.querySelectorAll('.proton-measurement__skeleton').forEach((node) => node.remove());
    if (protonMeasurementTitle) protonMeasurementTitle.textContent = 'Não foi possível concluir a medição';
    if (protonMeasurementActions) protonMeasurementActions.hidden = false;
    if (protonCancelMeasurementBtn) protonCancelMeasurementBtn.hidden = true;
    if (protonCloseMeasurementBtn) protonCloseMeasurementBtn.hidden = false;
    protonManualMeasurementId = protonOptimizationRequestId;
    needsManualPingRecovery = ![...protonManualCandidates.values()].some(isManualRouteSelectable);
    renderProtonMeasuredRouteOptions();
    if (protonMeasurementCount && !protonMeasurementCount.textContent?.includes('de')) protonMeasurementCount.textContent = 'Nenhum servidor foi testado.';
    setProtonFeedback((err as Error)?.message || String(err), 'err');
    await updateStatus();
  } finally {
    stopProtonOptimizeAnimation();
    // O flag libera o botao de ativar em updateStatus() e os gatilhos que o
    // ignoram enquanto a medicao roda (ativar, trocar aba/rota, sair da conta).
    // Sem este reset, qualquer otimizacao - inclusive a automatica da abertura -
    // deixava o botao "Ativar Bypass" desativado ate reiniciar o programa.
    protonOptimizationInFlight = false;
    protonOptimizationRequestId = '';
    if (tabProton) tabProton.disabled = false;
    if (tabCustom) tabCustom.disabled = false;
    protonCountrySelect?.setDisabled(false);
    if (protonLogoutBtn) protonLogoutBtn.disabled = false;
    if (protonOptimizeBtn) protonOptimizeBtn.disabled = false;
    if (protonOptimizeBtnText) protonOptimizeBtnText.textContent = 'Otimizar rota';
    await updateStatus();
    queueProtonRouteDiscoveryAfterOptimization(needsManualPingRecovery);
  }
}

protonOptimizeBtn?.addEventListener('click', () => void optimizeProtonRoute());
protonCancelMeasurementBtn?.addEventListener('click', async () => {
  if (!protonOptimizationRequestId) return;
  protonCancelMeasurementBtn.disabled = true;
  protonCancelMeasurementBtn.textContent = 'Cancelando…';
  try { await window.api.cancelProtonOptimization(); } catch {}
});
protonRetryMeasurementBtn?.addEventListener('click', () => void optimizeProtonRoute());
protonCloseMeasurementBtn?.addEventListener('click', () => {
  if (!protonManualSelectionInFlight) closeProtonMeasurementDialog();
});
protonMeasurementDialog?.addEventListener('cancel', (event) => {
  event.preventDefault();
  if (!protonOptimizationInFlight && !protonManualSelectionInFlight) closeProtonMeasurementDialog();
});


async function atualizarStatusWgConf() {
  if (currentVpnMode === 'proton') {
    // O perfil Proton no disco (username + wireguard.conf) e o que a ativacao consome.
    // Depender so da verificacao de sessao bloqueava o botao quando ela falhava por
    // rede/helper com a conta ainda conectada (#312/#316/#317).
    hasSelectedConf = isProtonAuthenticated || protonProfileReady;
  } else {
    try {
      const nome = await window.api.getWgConfName();
      if (nome && nome.trim() && !nome.startsWith('ProtonVPN')) {
        hasSelectedConf = true;
        if (vpnConfigStatus) vpnConfigStatus.textContent = `Arquivo: ${nome}`;
      } else {
        hasSelectedConf = false;
        if (vpnConfigStatus) vpnConfigStatus.textContent = 'Nenhum arquivo (.conf) importado';
      }
    } catch {
      hasSelectedConf = false;
      if (vpnConfigStatus) vpnConfigStatus.textContent = 'Nenhum arquivo (.conf) importado';
    }
  }
}

async function initVpnSection() {
  try {
    const mode = await window.api.getVpnMode();
    currentVpnMode = mode || 'proton';
    if (tabProton && tabCustom && panelProton && panelCustom) {
      const isProton = currentVpnMode === 'proton';
      tabProton.classList.toggle('vpn-mode-tab--active', isProton);
      tabCustom.classList.toggle('vpn-mode-tab--active', !isProton);
      panelProton.hidden = !isProton;
      panelCustom.hidden = isProton;
    }
    await refreshProtonState();
    await atualizarStatusWgConf();
    // Com o túnel ligado (ou religando com o Windows), abrir a janela nunca troca a rota.
    const engaged = ['ACTIVE', 'CONNECTING'].includes(await window.api.getStatus());
    if (routePromptPending) {
      // Aguarda a resposta da pergunta de rota; answerProtonRoutePrompt retoma a abertura.
    } else if (currentVpnMode === 'proton' && isProtonAuthenticated && !engaged && shouldOptimizeProtonAutomatically()) {
      void optimizeProtonRoute(true);
    } else if (currentVpnMode === 'proton' && isProtonAuthenticated) {
      void discoverProtonRoutesInBackground(shouldMeasurePingForCurrentProtonRoutes());
    }
  } catch (err) {
    console.error('Erro ao inicializar seção VPN:', err);
  }
}

if (vpnImportBtn) {
  vpnImportBtn.addEventListener('click', async () => {
    try {
      const res = await window.api.importWgConf();
      if (res && res.success) {
        await atualizarStatusWgConf();
        await updateStatus();
        setVpnDropFeedback(`Arquivo ${res.fileName ?? 'WireGuard'} importado.`, 'ok');
      } else if (res?.error) {
        setVpnDropFeedback(res.error, 'bad');
      }
    } catch (err) {
      console.error('Falha ao importar config WireGuard:', err);
    }
  });
}

function setVpnDropActive(active: boolean) {
  vpnDropZone?.classList.toggle('vpn-drop-zone--active', active);
}

function setVpnDropFeedback(message: string, type: 'ok' | 'bad') {
  if (!vpnDropFeedback) return;
  vpnDropFeedback.hidden = false;
  vpnDropFeedback.className = `vpn-drop-feedback vpn-drop-feedback--${type}`;
  vpnDropFeedback.textContent = message;
  fitWindowToContent();
}

async function importDroppedWgFile(filePath: string) {
  if (!filePath.toLowerCase().endsWith('.conf')) {
    setVpnDropFeedback('Solte um arquivo WireGuard com extensão .conf.', 'bad');
    return;
  }

  setVpnDropFeedback('Validando configuração WireGuard...', 'ok');
  try {
    const res = await window.api.importWgConfFile(filePath);
    if (res?.success) {
      setVpnDropFeedback(`Arquivo ${res.fileName ?? 'WireGuard'} importado.`, 'ok');
      await atualizarStatusWgConf();
      await updateStatus();
    } else {
      setVpnDropFeedback(res?.error ?? 'Não foi possível importar este arquivo.', 'bad');
    }
  } catch (err) {
    setVpnDropFeedback(err instanceof Error ? err.message : String(err), 'bad');
  }
}

if (vpnDropZone) {
  vpnDropZone.addEventListener('click', () => vpnImportBtn?.click());
  vpnDropZone.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      vpnImportBtn?.click();
    }
  });
  // Quem entrega o caminho do arquivo é o Windows, pela janela inteira; só vale com o painel aberto.
  window.api.onFileDrop((type, paths) => {
    if (currentVpnMode !== 'custom') return;
    setVpnDropActive(type === 'enter' || type === 'over');
    if (type === 'drop' && paths[0]) void importDroppedWgFile(paths[0]);
  });
}

const vpnTestBtn = document.getElementById('vpnTestBtn') as HTMLButtonElement | null;
const vpnTestFeedback = document.getElementById('vpnTestFeedback') as HTMLElement | null;

if (vpnTestBtn && vpnTestFeedback) {
  vpnTestBtn.addEventListener('click', async () => {
    vpnTestBtn.disabled = true;
    vpnTestFeedback.classList.remove('vpn-test-feedback--ok', 'vpn-test-feedback--bad');
    vpnTestFeedback.classList.add('vpn-test-feedback--busy');
    vpnTestFeedback.hidden = false;
    vpnTestFeedback.textContent = 'Testando configuração...';
    fitWindowToContent();

    try {
      const r = await window.api.testWgConf();
      vpnTestFeedback.classList.remove('vpn-test-feedback--busy');
      if (r.ok) {
        vpnTestFeedback.classList.add('vpn-test-feedback--ok');
        const partes = [`Endpoint ${r.endpoint ?? '?'}`];
        if (r.resolvedIp) partes.push(`resolve para ${r.resolvedIp}`);
        if (r.active && r.exitInfo?.ip) {
          const geo = r.exitInfo.country ? ` [${r.exitInfo.country}]` : '';
          partes.push(`saída ativa ${r.exitInfo.ip}${geo}`);
        } else if (!r.active) {
          partes.push('bypass inativo, não foi possível confirmar a saída real');
        }
        vpnTestFeedback.textContent = `OK: ${partes.join(' · ')}`;
      } else {
        vpnTestFeedback.classList.add('vpn-test-feedback--bad');
        vpnTestFeedback.textContent = r.error ?? 'Falha no teste';
      }
    } catch (err) {
      vpnTestFeedback.classList.remove('vpn-test-feedback--busy');
      vpnTestFeedback.classList.add('vpn-test-feedback--bad');
      vpnTestFeedback.textContent = err instanceof Error ? err.message : String(err);
    } finally {
      vpnTestBtn.disabled = false;
      fitWindowToContent();
    }
  });
}

const vpsGuide = document.querySelector('.vps-guide');
if (vpsGuide) {
  vpsGuide.addEventListener('toggle', () => fitWindowToContent());
}

startupToggle.addEventListener('change', async () => {
  const wanted = startupToggle.checked;
  const result = await window.api.setStartup(wanted);
  if (!result.success) {
    startupToggle.checked = !wanted;
    alert(result.error ?? 'Não foi possível alterar a inicialização automática.');
  }
});


autoFailoverToggle?.addEventListener('change', async () => {
  if (!autoFailoverToggle) return;
  try {
    await window.api.setProtonSettings({ autoFailover: autoFailoverToggle.checked });
  } catch {
    autoFailoverToggle.checked = !autoFailoverToggle.checked;
  }
});

avoidFreeMexicoToggle?.addEventListener('change', async () => {
  if (!avoidFreeMexicoToggle) return;
  try {
    await window.api.setProtonSettings({ avoidFreeMexico: avoidFreeMexicoToggle.checked });
  } catch {
    avoidFreeMexicoToggle.checked = !avoidFreeMexicoToggle.checked;
  }
});


const appNotice = document.getElementById('appNotice');
window.api.onNotice((message) => {
  if (!appNotice) return;
  appNotice.textContent = message;
  appNotice.hidden = !message;
  appNotice.classList.toggle('proton-feedback--err', !message.endsWith('…'));
  fitWindowToContent();
});
// A troca automatica de rota deu certo: o cartao recarrega a rota em uso, e a mensagem da rota
// anterior ("Rota X selecionada!") deixa de valer.
window.api.onProtonRouteChanged?.(() => {
  setProtonFeedback('');
  void refreshProtonState();
});

// ---------------------------------------------------------------------------
// Modo desenvolvedor: so o toggle aqui (nas Configuracoes). Logs, trafego do tunel e
// report ficam numa janela aparte.
// ---------------------------------------------------------------------------
const DEV_KEY = 'phoenixlivebypass-dev-mode';
const devModeToggle = document.getElementById('devModeToggle') as HTMLInputElement;

async function setDevMode(on: boolean) {
  try {
    localStorage.setItem(DEV_KEY, on ? '1' : '0');
  } catch {
    /* ignore */
  }
  try {
    await window.api.setDevLogWindow(on);
  } catch (err) {
    console.error(err);
  }
  fitWindowToContent();
}

devModeToggle.addEventListener('change', () => {
  void setDevMode(devModeToggle.checked);
});

window.api.onDevLogWindowClosed?.(() => {
  devModeToggle.checked = false;
  try {
    localStorage.setItem(DEV_KEY, '0');
  } catch {
    /* ignore */
  }
  fitWindowToContent();
});

try {
  if (localStorage.getItem(DEV_KEY) === '1') {
    devModeToggle.checked = true;
    void setDevMode(true);
  }
} catch {
  /* ignore */
}

let protonRouteDiscoveryRetryInFlight = false;
async function retryProtonRouteDiscoveryAfterBoot(): Promise<void> {
  if (
    !protonRouteDiscoveryRetryPending
    || protonRouteDiscoveryRetryInFlight
    || currentVpnMode !== 'proton'
  ) return;
  protonRouteDiscoveryRetryInFlight = true;
  try {
    await refreshProtonState();
    if (protonRouteDiscoveryRetryPending && isProtonAuthenticated) {
      flushProtonRouteDiscovery();
    }
  } finally {
    protonRouteDiscoveryRetryInFlight = false;
  }
}

window.api.onRefreshStatus(() => {
  void updateStatus().then(() => retryProtonRouteDiscoveryAfterBoot());
});

// Card de trafego: o main manda uma amostra a cada 2s com o tunel ativo, e null quando ele cai.
const trafficCard = document.getElementById('trafficCard') as HTMLElement | null;
function formatBytes(bytes: number): string {
  return bytes >= 1e9 ? `${(bytes / 1e9).toFixed(2)} GB` : `${Math.round(bytes / 1e6)} MB`;
}
function setTrafficText(id: string, text: string) {
  const el = document.getElementById(id);
  if (el && el.textContent !== text) {
    el.textContent = text;
    el.classList.remove('traffic-tick');
    void el.offsetWidth; // reinicia a animacao de troca de valor
    el.classList.add('traffic-tick');
  }
}
window.api.onTunnelStats((stats) => {
  if (!trafficCard) return;
  const visivel = Boolean(stats);
  if (trafficCard.hidden === visivel) {
    trafficCard.hidden = !visivel;
    fitWindowToContent();
  }
  if (!stats) return;
  // Sem o adaptador ProTUN nao ha contadores de bytes: o card mostra so o ping, sem celulas vazias.
  const temContadores = stats.upMbps !== null && stats.downMbps !== null && stats.sentBytes !== null && stats.receivedBytes !== null;
  const mudouLayout = trafficCard.classList.contains('traffic-card--ping-only') === temContadores;
  trafficCard.classList.toggle('traffic-card--ping-only', !temContadores);
  trafficCard.querySelectorAll<HTMLElement>('[data-counters]').forEach((cell) => { cell.hidden = !temContadores; });
  if (mudouLayout) fitWindowToContent();
  if (temContadores) {
    setTrafficText('trafficUp', stats.upMbps!.toFixed(1));
    setTrafficText('trafficDown', stats.downMbps!.toFixed(1));
    setTrafficText('trafficSent', formatBytes(stats.sentBytes!));
    setTrafficText('trafficReceived', formatBytes(stats.receivedBytes!));
  }
  setTrafficText('trafficPing', stats.pingMs === null ? 'sem resposta' : `${stats.pingMs} ms`);
  trafficCard.classList.toggle('traffic-card--slow', stats.pingMs !== null && stats.pingMs > 150);
});

// ---------------------------------------------------------------------------
// Report de bug — dialog + IPC
// ---------------------------------------------------------------------------
const bugBtn = document.getElementById('bugBtn') as HTMLButtonElement | null;
const bugDialog = document.getElementById('bugDialog') as HTMLElement | null;
const bugBackdrop = document.getElementById('bugBackdrop') as HTMLElement | null;
const bugTitle = document.getElementById('bugTitle') as HTMLInputElement | null;
const bugDesc = document.getElementById('bugDesc') as HTMLTextAreaElement | null;
const bugIncludeLogs = document.getElementById('bugIncludeLogs') as HTMLInputElement | null;
const bugStatus = document.getElementById('bugStatus') as HTMLElement | null;
const bugCancel = document.getElementById('bugCancel') as HTMLButtonElement | null;
const bugSubmit = document.getElementById('bugSubmit') as HTMLButtonElement | null;
const bugForm = document.getElementById('bugForm') as HTMLElement | null;
const bugSkeleton = document.getElementById('bugSkeleton') as HTMLElement | null;
const bugSuccess = document.getElementById('bugSuccess') as HTMLElement | null;
const bugSuccessLink = document.getElementById('bugSuccessLink') as HTMLElement | null;
const bugDialogTitle = document.getElementById('bugDialogTitle') as HTMLElement | null;

function setBugStatus(msg: string, ok: boolean | null) {
  if (!bugStatus) return;
  bugStatus.textContent = msg;
  bugStatus.className = 'bug-status' + (ok === true ? ' bug-status--ok' : ok === false ? ' bug-status--err' : '');
}

function setBugLoading(loading: boolean) {
  if (!bugSubmit || !bugCancel || !bugTitle || !bugDesc || !bugIncludeLogs) return;
  bugSubmit.disabled = loading;
  bugCancel.disabled = loading;
  bugTitle.disabled = loading;
  bugDesc.disabled = loading;
  bugIncludeLogs.disabled = loading;
  bugSubmit.classList.toggle('bug-btn--loading', loading);
  const txt = bugSubmit.querySelector('.bug-btn__text') as HTMLElement | null;
  if (txt) txt.textContent = loading ? 'Salvando...' : 'Salvar';
  if (bugForm) bugForm.hidden = loading;
  if (bugSkeleton) bugSkeleton.hidden = !loading;
  const hint = document.querySelector('.bug-dialog__hint') as HTMLElement | null;
  if (hint) hint.hidden = loading;
}

function openBugDialog() {
  if (!bugDialog) return;
  // reset para estado de formulário
  bugDialog.classList.remove('bug-dialog--success');
  if (bugForm) bugForm.hidden = false;
  if (bugSkeleton) bugSkeleton.hidden = true;
  if (bugSuccess) bugSuccess.hidden = true;
  if (bugSuccessLink) bugSuccessLink.textContent = '';
  if (bugDialogTitle) bugDialogTitle.textContent = 'Reportar bug';
  const hint = document.querySelector('.bug-dialog__hint') as HTMLElement | null;
  if (hint) hint.hidden = false;
  if (bugCancel) bugCancel.textContent = 'Cancelar';
  if (bugSubmit) {
    bugSubmit.hidden = false;
    const txt = bugSubmit.querySelector<HTMLElement>('.bug-btn__text');
    if (txt) txt.textContent = 'Salvar';
  }
  setBugStatus('', null);
  setBugLoading(false);
  bugDialog.hidden = false;
  bugTitle?.focus();
  fitWindowToContent();
}
function closeBugDialog() {
  if (!bugDialog) return;
  bugDialog.hidden = true;
  setBugStatus('', null);
  setBugLoading(false);
  fitWindowToContent();
}

bugBtn?.addEventListener('click', openBugDialog);
bugBackdrop?.addEventListener('click', closeBugDialog);
bugCancel?.addEventListener('click', closeBugDialog);
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && bugDialog && !bugDialog.hidden) closeBugDialog();
  if (e.key === 'Escape' && settingsDialog && !settingsDialog.hidden) closeSettingsDialog();
  if (e.key === 'Escape' && guideDialog && !guideDialog.hidden) guideDialog.hidden = true;
});

bugSubmit?.addEventListener('click', async () => {
  const title = (bugTitle?.value ?? '').trim();
  if (!title) {
    setBugStatus('Informe um resumo do problema.', false);
    bugTitle?.focus();
    return;
  }
  // Relato sem descrição não dá para investigar (ver relato-descricao.ts).
  const faltaDescricao = problemaNaDescricao(bugDesc?.value, 'principal');
  if (faltaDescricao) {
    setBugStatus(faltaDescricao, false);
    bugDesc?.focus();
    return;
  }
  if (!bugSubmit || !bugCancel) return;
  setBugLoading(true);
  setBugStatus('', null);
  try {
    const file = await window.api.saveReport({
      title,
      description: bugDesc?.value ?? '',
      includeLogs: !!bugIncludeLogs?.checked,
    });
    // Estado de agradecimento: os inputs e as acoes somem, fica so a mensagem.
    setBugLoading(false);
    if (bugTitle) bugTitle.value = '';
    if (bugDesc) bugDesc.value = '';
    if (bugForm) bugForm.hidden = true;
    if (bugSuccess) bugSuccess.hidden = false;
    bugDialog?.classList.add('bug-dialog--success');
    const hint = document.querySelector('.bug-dialog__hint') as HTMLElement | null;
    if (hint) hint.hidden = true;
    if (bugDialogTitle) bugDialogTitle.textContent = 'Relato salvo';
    if (bugSuccessLink) bugSuccessLink.textContent = file;
    if (bugCancel) bugCancel.textContent = 'Fechar';
    bugSubmit.hidden = true;
    fitWindowToContent();
  } catch (err) {
    setBugStatus(String((err as Error)?.message ?? err), false);
    setBugLoading(false);
  }
});
