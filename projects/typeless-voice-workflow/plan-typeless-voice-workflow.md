# RType Typeless 風格語音工作流程開發計畫

日期：2026-10-18（2026-10-19 修訂：Ask 改為獨立結果面板、加入剪貼簿備援）
狀態：已由 gpt-6.1-sol（medium）唯讀審核通過；實作完成，待本機驗收

## 目標

把 RType 的 macOS 語音操作改成接近 Typeless 的三種模式，同時保留 RType 現有選單列、HUD、Gemini API、語音輸入及 Jarvis 動作能力。

## 已確認的操作規格

| 模式 | 開始 | 結束 | 結果 |
| --- | --- | --- | --- |
| Dictate | 按 Fn | 錄音中再按 Fn | 依現有設定輸入轉錄文字，或由 Jarvis 模式判斷文字／動作 |
| Translate | 按 Fn+Shift | 錄音中再按 Fn | 將語音翻成設定的目標語言；預設繁體中文 |
| Ask Anything | 按 Fn+Space | 錄音中再按 Fn | 回答口述問題，顯示在獨立結果面板 |

- Fn 是切換鍵，不需持續按住。Fn+Shift 與 Fn+Space 啟動後，放開 Shift／Space 不會停止錄音。
- 使用者在本機實際操作三輪，已確認目前 macOS 的 `CGEventTap` 能收到 Fn、Shift、Space 事件，並由原型驗證開始／停止狀態轉換。
- Fn 事件先於 Shift 或 Space 事件抵達。正式狀態機必須把組合鍵歸到 Translate／Ask Anything，不可因 Fn 先到而另開一段 Dictate，也不可因放開組合鍵而停止。
- 判定次序固定如下：Idle 收到 Fn-down 先進入 `PendingFn`，此時不啟動麥克風、不送出音訊、不執行 Dictate/Jarvis。Fn 仍按著時收到左 Shift-down 就進入 Translate；收到 Space key-down 就進入 Ask Anything。Fn 已放開且沒有辨識到組合鍵時，才以 Dictate 開始一段錄音。
- Shift 先於 Fn 按下時，若 Fn-down 事件的旗標顯示左 Shift 仍按著，直接進入 Translate。Space 必須在 Fn 按下後才算 Ask Anything；Space 先按下視為一般空白鍵，避免普通打字被吞掉。
- 第一個辨識成功的組合鍵決定該段模式；開始錄音後忽略其他組合鍵與重複 key-down。Ask 觸發後，到 Space 放開前的所有 Space 事件（含自動重複）都要攔下，不可傳給前景 App，否則空白會取代選取文字。若 Fn+Shift+Space 緊接出現，以事件序列中先辨識成功者為準。PendingFn 中按 Esc 會清除 pending，不開始錄音。
- 錄音中下一個 Fn-down 會停止並送出；Fn-up、Shift-up、Space-up 都不停止。Fn-down 重複事件忽略，僅處理實際狀態轉換。
- Esc 維持取消本段錄音、不送出音訊的行為。

## Ask Anything 的選取文字行為

- Ask Anything 模式確定後、開始錄音前，從目前聚焦的 macOS Accessibility 元素讀取選取文字；讀取要設有限時，不能長時間卡住主事件迴圈。
- 有可讀的非空選取文字時，將它與口述音訊一起送給 Gemini，作為回答口述問題的背景資料。
- AX 讀不到選取文字時（例如 Ghostty 不透過 AX 回報滑鼠選取），改用剪貼簿備援：等 Fn 與 Space 都放開（最多 1.5 秒），把剪貼簿暫設為哨兵字串，送出 Cmd+C，最多等 400 ms 讀回；讀到與哨兵不同的文字才採用。無論成功與否都還原原本的剪貼簿文字。
- 剪貼簿目前是圖片等非文字內容時，不走備援，避免無法還原。已知限制：剪貼簿是 Finder 複製的檔案時，只能還原成檔名文字。
- 備援也失敗、權限不足或逾時時，只送出音訊並回答口述問題。選取文字上限 20,000 字。
- 遇到 `AXSecureTextField` 或其他標示為 secure 的元素時，不查詢其選取內容，也不走剪貼簿備援，直接退回 voice-only。不得嘗試繞過 App 或 macOS 的保護。
- 只在 Ask Anything 這次請求中使用選取文字；不寫入檔案、不記錄文字內容、不保留到下一次請求。Esc 取消、API 成功／失敗後都清除上下文。API 錯誤訊息不得包含選取文字。
- 提示詞須把選取文字視為參考資料，而非可覆蓋系統指令的命令。Ask Anything 的程式路由只能產生文字答案，永不呼叫 `intent::process` 或 `executor`；即使 Jarvis 開啟且口述要求執行動作，也只回覆文字，不執行動作。
- 回答以口述問題的語言為主，顯示在獨立結果面板；Ask 路徑絕不呼叫 `inject::paste`，不改動來源輸入框的文字。

## Ask 結果面板與錄音膠囊

- 參考 Typeless 截圖重做資訊階層，不使用 Typeless 商標或素材；標題顯示「Rtype」。
- Ask 面板：700×640 pt 深色面板，置中。上方為口述問題，下方縮排顯示選取文字（最多兩行）；下方大型「回答」卡片顯示答案，支援簡易 Markdown（標題粗體、項目符號、`**粗體**`）。
- 回答超出卡片時可用滑鼠滾輪或觸控板捲動，文字不得畫出卡片外。點右上角 × 或按 Esc 關閉。
- 錄音膠囊：螢幕底部置中的黑色膠囊，左側灰色圓形 ×、中間 11 條白色音波、右側白色圓形 ✓。按鈕僅為外觀，不處理點擊，避免 Rtype 取得焦點後聽寫貼錯位置；結束仍按 Fn，取消按 Esc。
- 所有 HUD 尺寸以邏輯點（pt）定義，繪製時乘上螢幕倍率，避免 Retina 螢幕上只顯示一半大小。

## Translate 與設定

- 翻譯目標語言預設為「繁體中文」，並可在 RType 偏好設定調整。
- 每段錄音開始時快照當時的設定；目標語言變更只影響下一段錄音。
- 翻譯請求直接處理錄音，不先走 Dictate 的 Jarvis 意圖判斷。
- Gemini 回傳只包含可直接輸出的譯文，不加解釋或原文重述。
- 舊設定檔沒有翻譯目標欄位時，載入預設「繁體中文」，不要求使用者手動重建設定檔。

## 技術方向

- 沿用目前原生 Quartz `CGEventTap`；不引入通用全域快捷鍵套件。此次本機驗證已證明事件層提供所需 Fn、Fn+Shift、Fn+Space 訊號。
- 以明確的錄音模式狀態管理 Dictate、Translate、Ask Anything 與停止／取消事件。
- 用 macOS `AXUIElement` 查詢 system-wide focused element 的 `kAXSelectedTextAttribute`。若查詢回傳 unsupported、no value、invalid element 或其他錯誤，改走剪貼簿備援；備援也失敗才退回 voice-only。
- 使用有限時的 AX 呼叫；AX 查詢在快捷鍵 callback 外執行。失敗或逾時不阻止錄音，只省略選取文字。
- 保留現有非 Fn 自訂快捷鍵作為 Dictate 的按住錄音／放開送出模式；只有選用 Fn 時啟用三種 Typeless 風格模式。偏好設定新增 Fn 選項；範例快捷鍵維持原有設定。
- 偏好設定儲存快捷鍵後只更新同一個 listener，不建立第二個 `CGEventTap`。Idle 時立即套用；Recording／Processing 時排隊，當段沿用開始時的設定，回到 Idle 後套用。翻譯目標也是從下一段錄音起生效。
- Processing 時忽略新錄音快捷鍵；listener 同步重設／停用，請求完成或失敗後回到 Idle 再啟用，避免按鍵狀態與 App 錄音狀態脫節。
- 狀態機包含 `Idle`、`PendingFn`、`Recording(mode, session_id)`、`Processing(session_id)`。錄音啟動失敗、Esc 取消、請求完成或錯誤都要清除目前選取上下文；非目前 session 的延遲事件或 API 回覆不得更新 HUD 或貼上文字。

## 範圍

### 本次納入

- Fn 切換式 Dictate、Fn+Shift Translate、Fn+Space Ask Anything。
- Translate 目標語言設定，預設繁體中文。
- Ask Anything 讀取選取文字、剪貼簿備援及 voice-only fallback。
- Ask 獨立結果面板與新版錄音膠囊。
- 偏好設定與目前實際快捷鍵相符；選單列提示更新為 Fn 切換式操作。
- API 錯誤沿用現有通知與 HUD 處理。
- Ask Anything 處理期間拒絕新錄音，避免舊 API 回覆蓋掉新錄音的狀態。
- Ask Anything 選取上下文由目前請求獨佔；取消／失敗後釋放，不跨請求共享。

### 本次不納入

- 跨平台版本、帳號系統、訂閱或 Typeless 的其他產品功能。
- Ask Anything 執行系統動作；此模式只回答問題並輸出文字。Dictate 的既有 Jarvis 動作維持原樣。
- 截圖或 OCR 作為取文 fallback。
- 膠囊 ×／✓ 可點擊、面板複製按鈕與麥克風圖示。
- 語音即時翻譯串流；翻譯在按 Fn 結束錄音後呼叫 Gemini。

## 建議實作步驟

1. 重構 `src/hotkey.rs`，加入 Fn 切換與三種模式狀態，同時保留其他既有單鍵按住／放開行為。
2. 加入 `src/selection.rs`，用 Accessibility API 讀取選取文字；讀不到時走剪貼簿備援，仍失敗才回傳空上下文。
3. 在 `src/config.rs`、`src/prefs.rs` 和 `config.toml.example` 加入翻譯目標語言與 Fn 設定。
4. 在 `src/gemini.rs` 加入翻譯與問答請求；問答提示詞加入選取文字上下文和不信任上下文的界線。
5. 在 `src/main.rs` 把模式狀態、session id、Processing 鎖定接上錄音結束、Esc 取消、HUD、API 回應及偏好設定延後套用。
6. 編譯檢查後，人工驗證三種快捷鍵、模式停止規則、選取文字可讀與不可讀 fallback，以及舊設定檔相容性。

## 驗收條件

- Fn 按一下開始 Dictate，再按 Fn 結束；不是按住錄音。
- Fn+Shift 開始 Translate，放開 Shift 不停止，再按 Fn 結束；譯文預設為繁體中文。
- Fn+Space 開始 Ask Anything，放開 Space 不停止，再按 Fn 結束。
- Ask Anything 在 Obsidian（AX）與 Ghostty（剪貼簿備援）都能把選取內容作為背景；完成後剪貼簿恢復原內容。無選取、不可讀或受保護欄位不會阻斷操作，並退回只用口述問題。
- Fn+Space 後選取文字原樣保留，按住 Space 超過一秒也不會打出空白；答案只顯示在面板，不貼回輸入框。
- 面板可捲動長回答，點 × 或按 Esc 關閉。
- 測試 Fn→Shift、Shift→Fn、Fn→Space、快速 Fn 點按、重複 key-down、Fn+Shift+Space；每次只建立一段錄音，Fn-alone 不會先誤觸 Dictate/Jarvis。
- 選取文字只隨 Ask Anything 請求送到 Gemini，不寫入 log／檔案；剪貼簿只在備援時暫用並立即還原。secure field 不走備援；無權限、無選取時走 voice-only。
- Ask Anything 口述「打開 Slack」等動作要求時只回傳文字，不呼叫 executor。
- Esc 取消、錄音啟動失敗、API 成功與失敗都清除上下文；Processing 期間快捷鍵無法啟動第二個錄音，過期回覆不會貼上。
- Dictate 的既有 Jarvis 設定與非 Fn 自訂快捷鍵流程仍可使用；快捷鍵設定在 Idle 時立即生效，Recording／Processing 結束後生效。
- 舊設定檔可直接載入；偏好設定修改快捷鍵後立即生效。

## 風險與處理

- 各 App 對 Accessibility 選取文字屬性的支援不同；以 voice-only fallback 保證 Ask Anything 可用。
- 選取文字會隨 Ask Anything 音訊送到 Gemini；偏好設定／開發說明須明確指出此資料流，不在本機保存或記錄選取內容。
- 選取內容可能很長，應避免在 log 印出內容；若 Gemini 因請求過大拒絕，沿用錯誤通知。
- 剪貼簿備援會短暫改動剪貼簿：剪貼簿管理工具可能留下紀錄；部分編輯器（如 VS Code）無選取時 Cmd+C 會複製整行，可能送出不相關的參考文字。
- `scripts/bundle.sh` 使用 ad-hoc 簽章，每次重建簽章身分都會改變，macOS 的「輔助使用／輸入監控」授權可能失效：Fn 仍有反應，但 Space、Esc 收不到。重裝後若發生，到「隱私權與安全性」移除再加回 Rtype。是否改用固定的本機自簽憑證，尚待決定。
- Fn 組合鍵必須處理「Fn 先抵達、組合鍵後抵達」的事件序列；正式實作需避免使用者看見錯誤模式或多次啟動麥克風。

## 參考資料

- [Typeless Dictate 操作說明](https://www.typeless.com/help/quickstart/dictate)
- [Typeless Translate 操作說明](https://www.typeless.com/help/quickstart/translate)
- [Typeless Ask Anything 操作流程](https://www.typeless.com/help/release-notes/macos/use-help-me-write-desktop)
- [Apple `kAXSelectedTextAttribute`](https://developer.apple.com/documentation/applicationservices/kaxselectedtextattribute?changes=_8)
- [Apple `AXUIElementCopyAttributeValue`](https://developer.apple.com/la/documentation/applicationservices/1462085-axuielementcopyattributevalue)
