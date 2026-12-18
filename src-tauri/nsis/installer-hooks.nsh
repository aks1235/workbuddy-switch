; NSIS 安装器钩子：释放随包分发的 Agent Companion 运行时文件占用。
;
; agent-studio-runtime.exe 由应用从安装目录拉起，作为共享后台服务运行；即使应用
; 已退出，它也会驻留一段时间，且无窗口、普通 WM_CLOSE 无法关闭。安装器覆盖或删除
; 该文件时会遇到占用（“终止”按钮也无效），因此复制/删除文件前先强制结束它。
;
; 应用内自动更新会先按 PID 精确结束运行时；这里兜底手动运行安装包、从旧版本升级
; 以及卸载程序等场景。

!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog 'taskkill /F /IM agent-studio-runtime.exe /T'
  Pop $0
  Sleep 300
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog 'taskkill /F /IM agent-studio-runtime.exe /T'
  Pop $0
  Sleep 300
!macroend
