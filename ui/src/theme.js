// Aplica o tema antes do CSS carregar para não piscar claro. Padrão: escuro.
try {
  document.documentElement.dataset.theme =
    localStorage.getItem('phoenixlivebypass-theme') === 'light' ? 'light' : 'dark';
} catch {
  document.documentElement.dataset.theme = 'dark';
}
