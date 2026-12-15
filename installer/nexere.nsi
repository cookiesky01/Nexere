; Nexere 安装脚本（NSIS 3.x / Unicode）
; 编译：installer\build-installer.ps1（推荐，带版本/新鲜度校验）或 makensis /V2 installer\nexere.nsi
; 路径一律基于 ${__FILEDIR__}，不依赖当前工作目录。
Unicode true
SetCompressor /SOLID lzma
SetCompressorDictSize 64

!define PRODUCT_NAME    "Nexere"
!define PRODUCT_VERSION "0.9.4"
!define PRODUCT_PUBLISHER "Nexere"
!define PRODUCT_EXE     "Nexere.exe"
!define UNINST_KEY      "Software\Microsoft\Windows\CurrentVersion\Uninstall\Nexere"
!define WEBVIEW2_GUID   "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "${PRODUCT_NAME} ${PRODUCT_VERSION}"
OutFile "${__FILEDIR__}\..\dist\Nexere_${PRODUCT_VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\${PRODUCT_NAME}"
InstallDirRegKey HKCU "Software\${PRODUCT_NAME}" "InstallDir"
RequestExecutionLevel user
BrandingText "Nexere · 跨平台远程运维客户端"

VIProductVersion "0.9.4.0"
VIAddVersionKey "ProductName"     "${PRODUCT_NAME}"
VIAddVersionKey "CompanyName"     "${PRODUCT_PUBLISHER}"
VIAddVersionKey "FileDescription" "${PRODUCT_NAME} 安装程序"
VIAddVersionKey "FileVersion"     "${PRODUCT_VERSION}"
VIAddVersionKey "ProductVersion"  "${PRODUCT_VERSION}"
VIAddVersionKey "LegalCopyright"  "© 2026 Nexere"

!include "MUI2.nsh"

!define MUI_ABORTWARNING
!define MUI_ICON   "${__FILEDIR__}\..\apps\desktop\src-tauri\icons\icon.ico"
!define MUI_UNICON "${__FILEDIR__}\..\apps\desktop\src-tauri\icons\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${PRODUCT_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "立即启动 Nexere"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"

LangString DESC_Main    ${LANG_SIMPCHINESE} "Nexere 桌面客户端主程序（必需）。"
LangString DESC_Desktop ${LANG_SIMPCHINESE} "在桌面创建启动图标。"

Function .onInit
  SetShellVarContext current
  ; 检测 WebView2 运行时（Tauri 依赖）
  ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\${WEBVIEW2_GUID}" "pv"
  StrCmp $0 "" 0 wv_ok
  ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\${WEBVIEW2_GUID}" "pv"
  StrCmp $0 "" 0 wv_ok
  ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\${WEBVIEW2_GUID}" "pv"
  StrCmp $0 "" 0 wv_ok
  MessageBox MB_YESNO|MB_ICONEXCLAMATION "未检测到 Microsoft Edge WebView2 运行时，Nexere 依赖它来渲染界面。$\r$\n$\r$\n点击“是”打开官方下载页，安装完成后请重新运行本安装程序。" IDNO wv_abort
  ExecShell "open" "https://developer.microsoft.com/zh-cn/microsoft-edge/webview2/"
wv_abort:
  Abort
wv_ok:
FunctionEnd

Function un.onInit
  ; 卸载器同样固定为"当前用户"上下文，避免在管理员/其他用户上下文下找不到快捷方式与注册表项。
  SetShellVarContext current
FunctionEnd

Section "Nexere 桌面端（必需）" SecMain
  SectionIn RO
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File "/oname=${PRODUCT_EXE}" "${__FILEDIR__}\..\apps\desktop\src-tauri\target\release\nexere-desktop.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateDirectory "$SMPROGRAMS\Nexere"
  CreateShortCut "$SMPROGRAMS\Nexere\Nexere.lnk" "$INSTDIR\${PRODUCT_EXE}"
  CreateShortCut "$SMPROGRAMS\Nexere\卸载 Nexere.lnk" "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "Software\${PRODUCT_NAME}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName"     "${PRODUCT_NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion"  "${PRODUCT_VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher"       "${PRODUCT_PUBLISHER}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon"     "$INSTDIR\${PRODUCT_EXE}"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" 14000
SectionEnd

Section "桌面快捷方式" SecDesktop
  CreateShortCut "$DESKTOP\Nexere.lnk" "$INSTDIR\${PRODUCT_EXE}"
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain}    $(DESC_Main)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} $(DESC_Desktop)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  Delete "$INSTDIR\${PRODUCT_EXE}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Nexere\Nexere.lnk"
  Delete "$SMPROGRAMS\Nexere\卸载 Nexere.lnk"
  RMDir "$SMPROGRAMS\Nexere"
  Delete "$DESKTOP\Nexere.lnk"
  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "Software\${PRODUCT_NAME}"
SectionEnd