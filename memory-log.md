# Rtype Development Memory Log

## [2026-08-16] ChatGPT App 內語音貼上衝突 — 已改快捷鍵處理

### 目標與決策

- 使用者回報：在 ChatGPT 桌面 App 裡用 rtype 錄音時，很容易貼不上文字，懷疑是衝突。

### 驗證結果

- 已確認：ChatGPT.app 自帶一支全域按鍵監聽程序 `Contents/Resources/native/bare-modifier-monitor --key DoubleCommand --immediate`，監聽系統層級「連按兩下 Command」手勢，跟 rtype 用 `CGEventTap` 監聽 Right Cmd（`config.toml` 的 `hotkey = "RightCmd"`）屬於同一類機制，兩邊都在搶 Command 鍵事件。
- 目前判斷：rtype 按住／放開 Right Cmd 的節奏，容易被 ChatGPT 的 DoubleCommand 監聽誤判為連按兩下，觸發它自己的手勢行為、搶走視窗焦點，導致 rtype 執行 Cmd+V 貼上時焦點已經不在原本輸入框。
- 尚未確認：ChatGPT 那支監聽程序觸發後實際做了什麼（黑盒行為，不確定是彈窗、切換視窗還是其他）。

### 待處理事項

- 已建議使用者把 `hotkey` 從 `RightCmd` 換成非 Command 家族的鍵（`RightCtrl`／`RightAlt`／F5–F12），避開衝突。
- 已排查 Right Control 在本機的衝突風險：沒有 Karabiner／Hammerspoon／BetterTouchTool／Keyboard Maestro 在跑，沒有系統層級按鍵重新對應，目前唯一的全域按鍵監聽是 ChatGPT 的 DoubleCommand（只盯 Command 鍵，跟 Right Ctrl 無關）。Wispr Flow、Typeless 這兩個裝過的語音工具目前沒有常駐執行。
- 已執行：`~/.config/rtype/config.toml`（使用者本機實際設定，含 API key，不在 git 追蹤範圍）與 `config.toml.example`（repo 內範例檔）的 `hotkey` 都改成 `RightCtrl`。`CHANGELOG.md` 補上條目，commit 並 push 到 GitHub `main`。
- 待處理：使用者尚未重啟 rtype 套用新快捷鍵、也還沒實際在 ChatGPT App 裡測試新快捷鍵是否真的解決貼上問題。

## [2026-08-16] 優化轉錄提示詞（去贅詞、去重複、補標點）

### 目標與決策

- 使用者要求：轉錄時移除語助詞／贅詞（嗯、啊、呃、額）、偵測並修剪重複講的句子或詞（結巴、卡詞），並補上適當標點，同時要保留原本完整意思。

### 修改內容

- 改的是 `~/.config/rtype/config.toml` 的 `[prompt] system`（使用者本機設定檔，不在 git repo 內），不是程式碼；不需重新編譯，重啟 rtype 即生效。
- `config.toml.example`（repo 內的範例檔）尚未同步更新，內容還是舊版提示詞。

### 驗證結果

- 尚未確認：使用者還沒實際重啟測試新提示詞的效果。

### 待處理事項

- 等使用者測試回饋，視需要再調整提示詞用字。
- 視情況決定要不要把改進後的提示詞同步回 `config.toml.example`，讓其他環境安裝時也有這個版本。

## [2026-08-16] 語音無法貼上輸入框 — 已排除，CPU 空轉問題待修

### 目標與決策

- 使用者回報：語音錄完後無法貼到輸入框。
- 逐步排除：先確認不是貼上邏輯（`inject.rs`）本身的問題，而是流程更前面就中斷。

### 修改內容

- 在 `src/audio.rs` 暫時加入診斷用 `eprintln!`（麥克風裝置名稱、取樣率、聲道數、樣本數、RMS），確認根因後已移除，程式碼已還原成診斷前的狀態，未留下任何變動。

### 驗證結果

- 已確認：問題當下背景同時殘留兩個 rtype 程序（一支是重啟前的舊程序、一支是新開的），互搶麥克風與剪貼簿，判斷是造成貼上失敗的主因。關閉多餘程序、只留單一程序後，語音轉錄與貼上恢復正常（此回覆本身即為 rtype 貼上驗證）。
- 已確認：麥克風權限（TCC，`com.lianyiwei.rtype` auth_value=2）與系統層級收音都正常，不是權限或硬體問題。
- 已確認：加入診斷輸出後三次錄音測試，裝置皆為「MacBook Air的麥克風」，RMS 0.024–0.027，皆高於靜音門檻 0.01，運作正常。
- 已確認一個獨立、尚未修復的問題：事件迴圈回到待機狀態時，`ControlFlow::WaitUntil` 沒有被重置為 `Wait`/`Poll`，導致跑過一次錄音循環後 CPU 持續停在 79–86%，即使閒置也不降下來。

### 待處理事項（已完成，等待安裝到正式 App）

- 三項修法已實作於 `src/main.rs` 並通過 `cargo build` 與手動測試：
  1. 單一程序鎖：`acquire_single_instance_lock()` 用 `flock`（`LOCK_EX | LOCK_NB`）鎖 `~/.config/rtype/rtype.lock`；搶不到鎖時發系統通知並直接結束，不影響已在跑的程序。已手動測試：同時啟動兩個程序，第二個被擋下、第一個不受影響；結束後鎖自動釋放，可重新啟動。
  2. CPU 空轉：`about_to_wait` 補 `else` 分支，非 Recording/Processing 狀態時明確 `set_control_flow(ControlFlow::Wait)`。
  3. API 逾時：`reqwest::Client::builder().timeout(Duration::from_secs(15))` 取代 `Client::new()`（`main.rs` 建立 `App` 時）。
- 刻意不做：轉錄中按 Esc 取消（判斷與本次 bug 無因果關係，先不擴大範圍）。
- 已完成：`scripts/bundle.sh` 重新編譯正式版，安裝到 `/Applications/Rtype.app` 並重啟確認正常運作；CHANGELOG.md 補上 2026-08-16 條目；commit `20476bc` 已 push 到 GitHub `main`。這次修復到此結束。

## [2026-07-29] Freeform pet voice HUD

### 目標與決策

- 將原本有外框的 HUD 改為第 06 稿的自由漂浮式寵物介面。
- 使用原創 3D 黏土風桌面寵物，錄音時以青紫色訊號尾跡表達音量；轉錄等待時改為文字組塊與進度線。
- HUD 保持常駐、低干擾，不使用傳統視窗卡片或外框。

### 修改內容

- 新增 `assets/pet/rtype-pet-source.png` 作為內嵌寵物素材；載入時以 Rust `image` crate 將洋紅色去背。
- `src/hud.rs`：HUD 改為 360 x 112、無裝飾、透明視窗；實作寵物合成、23 段訊號尾跡、轉錄組塊與循環進度線。
- `src/audio.rs`：在錄音 callback 計算 RMS 音量，提供 HUD 動畫使用。
- `src/main.rs`：錄音和轉錄狀態都以 50 ms 更新 HUD，並傳入即時音量。
- 設計參考保留於 `designs/pet-concepts/06-freeform-signal-tail.png`。

### 驗證結果

- `cargo fmt`：通過。
- `cargo check --message-format=short`：通過。
- `git diff --check`：通過。

### 待處理事項

- 在實機上確認透明視窗與 softbuffer 在目標 macOS 版本的視覺表現。
- 依實際麥克風靈敏度調整尾跡的 RMS 放大係數與動畫速度。
