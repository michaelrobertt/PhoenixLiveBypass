import './api'
import './style.css'
import { problemaNaDescricao } from './relato-descricao'

const api = window.api;

const logConsole = document.getElementById('logConsole')!;
const bugNoteInput = document.getElementById('bugNoteInput') as HTMLTextAreaElement;
const reportBugBtn = document.getElementById('reportBugBtn') as HTMLButtonElement;
const copyDiagBtn = document.getElementById('copyDiagBtn') as HTMLButtonElement;
const openLogFolderBtn = document.getElementById('openLogFolderBtn') as HTMLButtonElement;
const devHint = document.getElementById('devHint')!;

const MAX_LOG_CHARS = 120_000;
// O watcher entrega um chunk por linha; escrever e rolar a cada chunk forca um
// reflow por linha. Acumula e aplica uma vez por frame, mantendo a posicao de
// leitura de quem rolou para tras.
let pendingLogChunk = '';
let logFlushScheduled = false;

function flushLog(): void {
  logFlushScheduled = false;
  const chunk = pendingLogChunk;
  if (!chunk) return;
  pendingLogChunk = '';
  const atBottom = logConsole.scrollTop + logConsole.clientHeight >= logConsole.scrollHeight - 24;
  logConsole.textContent += chunk;
  if (logConsole.textContent.length > MAX_LOG_CHARS) {
    logConsole.textContent = logConsole.textContent.slice(-MAX_LOG_CHARS);
  }
  if (atBottom) logConsole.scrollTop = logConsole.scrollHeight;
}

function appendLog(chunk: string) {
  pendingLogChunk += chunk;
  if (logFlushScheduled) return;
  logFlushScheduled = true;
  requestAnimationFrame(flushLog);
}

api.onLogChunk((chunk) => appendLog(chunk));
void (async () => {
  logConsole.textContent = '';
  try {
    const r = await api.startLogWatch();
    devHint.textContent = `Logs ao vivo · ${r.path}`;
  } catch (err) {
    appendLog(`(falha ao observar log: ${err instanceof Error ? err.message : String(err)})\n`);
  }
})();

copyDiagBtn.addEventListener('click', async () => {
  copyDiagBtn.disabled = true;
  try {
    const { text } = await api.getDiagnostic(bugNoteInput.value);
    await navigator.clipboard.writeText(text);
    devHint.textContent = 'Diagnóstico copiado para a área de transferência.';
  } catch (err) {
    devHint.textContent = err instanceof Error ? err.message : String(err);
  } finally {
    copyDiagBtn.disabled = false;
  }
});

reportBugBtn.addEventListener('click', async () => {
  const faltaDescricao = problemaNaDescricao(bugNoteInput.value, 'diagnostico');
  if (faltaDescricao) {
    devHint.textContent = faltaDescricao;
    bugNoteInput.focus();
    return;
  }
  reportBugBtn.disabled = true;
  devHint.textContent = 'Salvando relato...';
  try {
    const file = await api.saveReport({ title: 'Relato', description: bugNoteInput.value, includeLogs: true });
    devHint.textContent = `Relato salvo em ${file}. Nada foi enviado.`;
  } catch (err) {
    devHint.textContent = err instanceof Error ? err.message : String(err);
  } finally {
    reportBugBtn.disabled = false;
  }
});

openLogFolderBtn.addEventListener('click', async () => {
  try {
    const dir = await api.openLogFolder();
    devHint.textContent = `Pasta: ${dir}`;
  } catch (err) {
    devHint.textContent = err instanceof Error ? err.message : String(err);
  }
});
