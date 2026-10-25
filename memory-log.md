# Rtype Development Memory Log

## [2026-08-16] 貼上內容變成舊剪貼簿內容 — 已修復並安裝

### 目標與決策

- 使用者回報：如果貼上前剪貼簿裡有複製過文字，語音轉錄貼上時偶爾會貼出「之前複製的舊內容」，不是這次轉錄的文字。

### 驗證結果

- 已確認根因：`inject.rs` 的 `paste()` 流程是「寫入新文字 → 等 50ms → 送 Cmd+V → 等 50ms → 函式結束時 `ClipboardGuard` 立刻還原舊剪貼簿內容」。第二個 50ms 是假設目標 App 這時已經讀完剪貼簿完成貼上，但像 ChatGPT 這種 Electron App 處理按鍵事件較慢，實際讀取剪貼簿的時間點可能晚於我們還原的時間點，導致 App 貼到已經被還原的舊內容。這是機率性的 race condition，能解釋「只有剪貼簿曾經有內容時才會發生」的現象。

### 待處理事項

- 已提出修法：把還原前的等待時間從 50ms 拉長到約 300ms，改動侷限在 `inject.rs` 一行。等使用者核准後才動手（尚未修改任何程式碼）。
- 已跟使用者說明取捨：`paste()` 的等待是同步阻塞在主執行緒（`std::thread::sleep`），延遲期間 rtype 的事件迴圈（含快捷鍵）會被卡住。等待時間設太長（例如 1000ms）會讓連續快速使用時感覺卡頓。
- 已執行：使用者確認維持 300ms。`inject.rs` 還原前等待從 50ms 改為 300ms，`cargo build` 通過，`scripts/bundle.sh` 重新編譯安裝到 `/Applications/Rtype.app` 並重啟。
- 待處理：使用者尚未實際測試新版本是否解決貼到舊剪貼簿內容的問題；也尚未 commit/push 這次的 `inject.rs` 改動。
- 新狀況：使用者回報按快捷鍵沒反應。已確認 TCC 資料庫查不到 rtype 的「輔助使用」／「輸入監控」授權紀錄。判斷是今天多次用 ad-hoc 簽名（`codesign -s -`）重新編譯安裝，每次簽章識別碼不同，macOS 把它當成不同 App，之前的授權失效。已請使用者到系統設定重新授權「輔助使用」與「輸入監控」給 Rtype，並完全重啟 App。待使用者操作完回報結果。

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
- 已重啟 rtype 套用 `RightCtrl`，但使用者回報 MacBook Air 鍵盤沒有實體右 Control 鍵，`RightCtrl` 不可行，需要改選其他鍵。
- 已確認：`hotkey.rs` 目前只支援單一鍵（修飾鍵或 F 鍵），不支援組合鍵；使用者曾問「右 Cmd + 右 Shift」這種組合鍵，若要做需改 `hotkey.rs` 加組合鍵偵測，範圍較大，尚未決定要不要做。
- 已排查 Right Option（Right Alt）無已知衝突（無 Karabiner 等重新對應工具、無系統層級綁定、唯一的全域監聽仍是 ChatGPT 的 DoubleCommand，只認 Command 鍵）。
- 已執行：`~/.config/rtype/config.toml` 與 `config.toml.example` 的 `hotkey` 從 `RightCtrl` 改成 `RightAlt`（因為使用者的 MacBook Air 鍵盤沒有實體右 Control 鍵），已重啟 App。
- 待處理：`CHANGELOG.md` 上一版寫的是 `RightCtrl`，跟目前 repo 內容（`RightAlt`）不一致，尚未更新說明並重新 commit/push，等使用者確認。實際在 ChatGPT App 測試是否解決貼上問題也還沒做。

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
