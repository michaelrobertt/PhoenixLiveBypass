# Usa o instalador como uma pessoa usaria. Só para máquina descartável: instala um driver de rede
# e apaga os dados do app no final.
param([string]$Instalador, [string]$Prints)
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'Rode só em uma máquina de teste (defina CI=1).' }
$Instalador = (Resolve-Path $Instalador).Path
$Prints = (Resolve-Path $Prints).Path
$pasta = "$env:LOCALAPPDATA\PhoenixLiveBypass"
$exe = "$pasta\PhoenixLiveBypass.exe"
$atalho = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\PhoenixLiveBypass.lnk"
$registro = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\PhoenixLiveBypass'
$wiresock = 'C:\Program Files\WireSock*\*\wiresock-client.exe'

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class Janela {
  [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
  [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsHungAppWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
  struct RECT { public int L, T, R, B; }
  public static void Clica(IntPtr janela, IntPtr botao) {
    RECT r; SetForegroundWindow(janela); GetWindowRect(botao, out r);
    SetCursorPos((r.L + r.R) / 2, (r.T + r.B) / 2);
    System.Threading.Thread.Sleep(150);
    mouse_event(2, 0, 0, 0, IntPtr.Zero); mouse_event(4, 0, 0, 0, IntPtr.Zero);
  }
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  public static string Texto(IntPtr h) { var s = new StringBuilder(200); GetWindowText(h, s, 200); return s.ToString(); }
}
'@
function Foto($nome) {
  try {
    $t = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $b = New-Object Drawing.Bitmap $t.Width, $t.Height
    [Drawing.Graphics]::FromImage($b).CopyFromScreen(0, 0, 0, 0, $b.Size)
    $b.Save("$Prints\$nome.png")
  } catch { "sem print: $_" }
}
function Confere($oque, $ok) { if ($ok) { "OK    $oque" } else { Foto 'falha'; throw "FALHOU: $oque" } }
function Espera($oque, $segundos, [scriptblock]$teste) {
  $fim = (Get-Date).AddSeconds($segundos)
  while (-not (& $teste)) { if ((Get-Date) -gt $fim) { break }; Start-Sleep -Milliseconds 300 }
  Confere $oque (& $teste)
}
function Aberto { [bool](Get-Process PhoenixLiveBypass -ErrorAction SilentlyContinue) }

Confere 'máquina começa sem WireSock e sem o app' (-not (Test-Path $wiresock) -and -not (Test-Path $exe))

'--- primeira instalação, clicando'
$p = Start-Process $Instalador -PassThru
$n = 0; $fim = (Get-Date).AddMinutes(8)
while (-not $p.HasExited) {
  if ((Get-Date) -gt $fim) { Foto 'falha'; throw 'o instalador não terminou' }
  Start-Sleep -Milliseconds 900
  $p.Refresh()
  if ($p.MainWindowHandle -eq 0) { continue }
  $botao = [Janela]::GetDlgItem($p.MainWindowHandle, 1)
  if ($botao -eq 0 -or -not [Janela]::IsWindowEnabled($botao)) { continue }
  $n++; $texto = [Janela]::Texto($botao); "tela $n, botão: $texto, travada: $([Janela]::IsHungAppWindow($p.MainWindowHandle))"
  Foto "tela-$n"
  if ($n -gt 12) {
    Get-CimInstance Win32_Process | Where-Object { $_.ParentProcessId -eq $p.Id -or $_.Name -match 'Phoenix|WebView|wiresock' } |
      Format-Table ProcessId, ParentProcessId, Name, CommandLine -AutoSize -Wrap | Out-String -Width 200
    $p.Threads | Format-Table Id, ThreadState, WaitReason | Out-String
    throw 'o botão não responde'
  }
  [Janela]::Clica($p.MainWindowHandle, $botao)
}
Confere 'instalador terminou sem erro' ($p.ExitCode -eq 0)
Confere 'app instalado' (Test-Path $exe)
Confere 'atalho no menu Iniciar' (Test-Path $atalho)
Confere 'aparece em Aplicativos do Windows' ((Get-ItemProperty $registro).DisplayVersion)
$cliente = Get-Item $wiresock -ErrorAction SilentlyContinue | Select-Object -First 1
Confere 'WireSock instalado sozinho' ($null -ne $cliente)
Confere "WireSock assinado, versão $($cliente.VersionInfo.FileVersion)" ((Get-AuthenticodeSignature $cliente).Status -eq 'Valid')
Confere 'instalador baixado foi apagado' (-not (Get-ChildItem $pasta -Filter 'wiresock-setup-*'))
Espera 'app abriu ao concluir' 30 { Aberto }
Start-Sleep 8
Foto 'app-aberto'
Confere 'app continua aberto' (Aberto)

'--- atualização com o app aberto'
$p = Start-Process $Instalador '/S' -PassThru -Wait
Confere 'atualizou sem erro' ($p.ExitCode -eq 0)
Confere 'fechou o app antes' (-not (Aberto))

'--- versão 1.0.0 aberta: não sabe fechar sozinha, então nada pode ser forçado'
gh release download phoenix-v1.0.0 -R michaelrobertt/PhoenixLiveBypass -p PhoenixLiveBypass.exe -D "$env:TEMP\v1"
$v1 = Start-Process "$env:TEMP\v1\PhoenixLiveBypass.exe" -PassThru
Start-Sleep 6
$p = Start-Process $Instalador '/S' -PassThru -Wait
Confere 'instalador desistiu e avisou pelo código' ($p.ExitCode -ne 0)
$v1.Refresh(); Confere 'a 1.0.0 continuou aberta' (-not $v1.HasExited)
Stop-Process $v1; $v1.WaitForExit()

'--- desinstalação com o app aberto'
Start-Process $exe; Espera 'app reabriu' 20 { Aberto }; Start-Sleep 5
Start-Process "$pasta\uninstall.exe" '/S /DELETEAPPDATA'
Espera 'app removido' 90 { -not (Test-Path $exe) -and -not (Test-Path $registro) -and -not (Test-Path $atalho) }
Confere 'app fechado' (-not (Aberto))
Espera 'dados apagados' 15 { -not (Test-Path $pasta) }
Confere 'WireSock preservado, outro programa pode usar' (Test-Path $wiresock)
'TUDO CERTO'
