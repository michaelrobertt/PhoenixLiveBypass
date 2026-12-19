; Ganchos do instalador gerado pelo Tauri.

; Fecha o app direito (desliga o túnel e reabre o Discord). O modelo do Tauri só sabe matar o
; processo, e não consegue matar o que roda como administrador.
!macro FecharApp EXE
  ${Do}
    ExecWait '"${EXE}" --quit' $0
    ${If} $0 = 0
      ${ExitDo}
    ${EndIf}
    IfSilent 0 +2
      Abort
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "O PhoenixLiveBypass ainda está aberto.$\r$\n$\r$\nClique com o botão direito no ícone dele, perto do relógio, escolha Sair e depois clique em Repetir." IDRETRY +2
      Abort
  ${Loop}
!macroend

!macro NSIS_HOOK_PREINSTALL
  DetailPrint "Fechando o PhoenixLiveBypass, se estiver aberto..."
  InitPluginsDir
  File "/oname=$PLUGINSDIR\plb-fechar.exe" "${MAINBINARYSRCPATH}"
  !insertmacro FecharApp "$PLUGINSDIR\plb-fechar.exe"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "Preparando o WireSock, que faz o túnel. Aceite o pedido do Windows..."
  ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --setup-wiresock $HWNDPARENT' $0
  ${If} $0 <> 0
    DetailPrint "O WireSock não foi instalado agora. O app tenta de novo ao ativar."
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro FecharApp "$INSTDIR\${MAINBINARYNAME}.exe"
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Só o que o app criou, e só se a pessoa marcou "apagar os dados".
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    Delete "$LOCALAPPDATA\${PRODUCTNAME}\settings.json"
    Delete "$LOCALAPPDATA\${PRODUCTNAME}\proton-session.bin"
    Delete "$LOCALAPPDATA\${PRODUCTNAME}\custom-profile.bin"
    RMDir /r "$LOCALAPPDATA\${PRODUCTNAME}\logs"
    RMDir /r "$LOCALAPPDATA\${PRODUCTNAME}\run"
    RMDir /r "$LOCALAPPDATA\${PRODUCTNAME}\probe"
    RMDir "$LOCALAPPDATA\${PRODUCTNAME}"
  ${EndIf}
!macroend
