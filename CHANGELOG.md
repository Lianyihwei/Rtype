## [2026-12-05]
- 新增 README 與 MIT 授權（著作權人 Yihwei Lian）。
- 從預設分支移除開發筆記 memory-log.md。

## [2026-10-25]
- 移除自訂快捷鍵（RightCmd／RightCtrl／RightAlt／F5–F12 的按住說話），只保留 Fn 系列：Fn 語音輸入、Fn+左Shift 翻譯、Fn+Space 問答、Esc 取消。
- 偏好設定的快捷鍵下拉選單改為唯讀說明。
- `config.toml` 不再使用 `hotkey` 欄位；舊設定檔保留此欄位仍可正常載入（一律視為 Fn），下次儲存時移除。

## [2026-08-16]
- 修復重複程序互搶麥克風／剪貼簿導致語音無法貼上的問題：新增單一程序鎖（`~/.config/rtype/rtype.lock`），重複啟動時擋下並跳系統通知。
- 修復閒置時 CPU 持續偏高的問題：事件迴圈回到待機狀態時正確重置 `ControlFlow`。
- Gemini API 呼叫新增 15 秒逾時，避免網路異常時無限期卡住。
- 預設快捷鍵改為 `RightCtrl`（原為 `RightCmd`）：避免與 ChatGPT 桌面 App 自帶的 Command 鍵全域監聽衝突，導致貼上失敗。

## [2026-07-29]
- 改用自由式寵物 HUD：錄音時以即時音量驅動青紫訊號尾跡，轉錄時顯示組塊與進度線。
- 新增 macOS App icon 與語音辨識／麥克風用途說明，修正 macOS 26 因缺少權限說明而終止的問題。
- 補強錄音、即時轉錄、偏好設定與 Jarvis 動作流程。

## [2026-07-05] v0.2.0
- **Jarvis 模式**：AI 自動偵測語音意圖，判斷是輸入文字或執行動作
- 支援三種 action：`search_web`（Google 搜尋）、`open_app`（開啟 App）、`open_url`（開啟網址）
- 偏好設定新增「Jarvis 模式」開關 checkbox
- Config 新增 `jarvis_mode` 欄位（預設 true）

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
