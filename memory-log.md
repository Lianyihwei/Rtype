# Rtype Development Memory Log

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
- 待處理：使用者尚未決定是否要重新編譯安裝到 `/Applications/Rtype.app`（目前該正式版仍是修復前的版本，只有 `target/debug` 是新版）。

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
