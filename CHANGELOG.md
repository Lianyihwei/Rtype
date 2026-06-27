## [2026-06-27] v0.1.2
- 新增偏好設定 UI：tray 右鍵選「偏好設定…」開啟 NSAlert 視窗
- 可在 UI 中修改 API Key、模型名稱、快捷鍵、自訂詞典，儲存後立即套用

## [2026-06-27] v0.1.1
- Esc 取消錄音：錄音中按 Esc 可丟棄音訊，不送 Gemini API
- 靜音保護：RMS 過低時自動略過轉錄，避免 hallucination
- 語音後處理：prompt 加入語氣詞移除、自我修正偵測、智慧標點
- 自訂詞典：config.toml 新增 vocabulary 欄位，提升專有名詞辨識準確度

## [2026-06-27]
- 初始版本：Rtype macOS 語音輸入工具（Rust）
- 使用 Gemini API 進行語音轉錄與中文校正
- 以 CGEventTap 實作全域快捷鍵監聽（替換 rdev，修復 macOS 15 SIGTRAP）
- PID 過濾排除 enigo 合成事件，避免貼上時觸發無限錄音循環
- SFSpeechRecognizer 持久化執行緒，支援多次語音輸入
- 浮動 HUD 顯示錄音及處理中狀態
- API 失敗時發送 macOS 系統通知
- 啟動時自動檢查 Accessibility 權限
- ClipboardGuard RAII 確保剪貼簿還原
- 設定檔權限警告（chmod 600）
