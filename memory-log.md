# Rtype Development Memory Log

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
