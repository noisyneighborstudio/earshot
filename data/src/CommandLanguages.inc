// Independent Ask Earshot preferences. The main app and dictation keep their
// own locale. Index zero follows the default for each setting.
static NSArray *languageKeys(void) {
    return @[ @"AskInterface", @"AskSpeech", @"AskPhrases", @"AskReplies" ];
}

int earshot_language(int setting) {
    @autoreleasepool {
        NSInteger value = [prefs() integerForKey:languageKeys()[setting]];
        return value >= 1 && value <= 4 ? (int)value : 0;
    }
}

static NSDictionary *translations(void) {
    static NSDictionary *strings;
    static dispatch_once_t once;
    dispatch_once(&once, ^{
      strings = @{
          @"Settings" : @[ @"설정", @"设置", @"設定" ],
          @"Guide" : @[ @"도움말", @"指南", @"指南" ],
          @"Stop" : @[ @"중지", @"停止", @"停止" ],
          @"Close" : @[ @"닫기", @"关闭", @"關閉" ],
          @"Retry" : @[ @"다시 시도", @"重试", @"重試" ],
          @"Test access" : @[ @"권한 확인", @"检查权限", @"檢查權限" ],
          @"Run" : @[ @"실행", @"运行", @"執行" ],
          @"Mic" : @[ @"마이크", @"麦克风", @"麥克風" ],
          @"Finish" : @[ @"완료", @"完成", @"完成" ],
          @"Reply" : @[ @"답변", @"回复", @"回覆" ],
          @"Type a command or search the guide" :
              @[ @"명령 입력 또는 도움말 검색", @"输入命令或搜索指南", @"輸入指令或搜尋指南" ],
          @"Text follow-up or /choose N" :
              @[ @"추가 질문 또는 /choose N", @"继续提问或 /choose N", @"繼續提問或 /choose N" ],
          @"Ask for every input" : @[ @"입력마다 확인", @"每次输入前询问", @"每次輸入前詢問" ],
          @"⌥ ↓ to read more · Esc to stop" :
              @[ @"⌥ ↓ 더 보기 · Esc 중지", @"⌥ ↓ 查看更多 · Esc 停止", @"⌥ ↓ 查看更多 · Esc 停止" ],
          @"⌥ Return to allow once · Esc to stop" : @[
              @"⌥ Return 한 번 허용 · Esc 중지", @"⌥ Return 允许一次 · Esc 停止",
              @"⌥ Return 允許一次 · Esc 停止"
          ],
          @"No matching commands." :
              @[ @"일치하는 명령이 없습니다.", @"没有匹配的命令。", @"沒有符合的指令。" ],
          @"Pointer drift" : @[ @"포인터 이동", @"指针偏移", @"指標偏移" ],
          @"8 points" : @[ @"8포인트", @"8 点", @"8 點" ],
          @"24 points" : @[ @"24포인트", @"24 点", @"24 點" ],
          @"Voice Commands…" : @[ @"음성 명령…", @"语音命令…", @"語音指令…" ],
          @"Control targeting" : @[ @"컨트롤 지정", @"定位控件", @"定位控制項" ],
          @"Local capture" : @[ @"로컬 캡처", @"本地截屏与录制", @"本機螢幕擷取" ],
          @"Text assistant" : @[ @"텍스트 도우미", @"文本助手", @"文字助理" ],
          @"Navigation" : @[ @"탐색", @"导航", @"導覽" ],
          @"Browser keys" : @[ @"브라우저 단축키", @"浏览器快捷键", @"瀏覽器快速鍵" ],
          @"Editing" : @[ @"편집", @"编辑", @"編輯" ],
          @"Meeting drafts" : @[ @"회의 초안", @"会议草稿", @"會議草稿" ],
          @"Screen assistance" : @[ @"화면 도우미", @"屏幕辅助", @"螢幕輔助" ],
          @"Offline commands" : @[ @"오프라인 명령", @"离线命令", @"離線指令" ],
          @"Live conversation" : @[ @"실시간 대화", @"实时对话", @"即時對話" ],
          @"Local model pilot" : @[ @"로컬 모델 시험판", @"本地模型试用", @"本機模型試用" ],
          @"Assistant setup…" : @[ @"도우미 설정…", @"助手设置…", @"助理設定…" ],
          @"Launch at login" : @[ @"로그인 시 실행", @"登录时启动", @"登入時啟動" ],
          @"Ask Earshot languages" : @[ @"Ask Earshot 언어", @"Ask Earshot 语言", @"Ask Earshot 語言" ],
          @"Bar controls" : @[ @"명령 막대", @"命令栏界面", @"指令列介面" ],
          @"Bar microphone" : @[ @"명령 막대 마이크", @"命令栏麦克风", @"指令列麥克風" ],
          @"Command phrases" : @[ @"명령 문구", @"命令短语", @"指令用語" ],
          @"Assistant replies" : @[ @"도우미 답변", @"助手回复", @"助理回覆" ],
          @"English" : @[ @"영어", @"英语", @"英文" ],
          @"Dictation language" : @[ @"받아쓰기 언어", @"听写语言", @"聽寫語言" ],
          @"All pilot packs" : @[ @"모든 시험 언어 팩", @"全部试用语言包", @"所有試用語言套件" ],
          @"Automatic" : @[ @"자동", @"自动", @"自動" ],
          @"Save" : @[ @"저장", @"保存", @"儲存" ],
          @"Cancel" : @[ @"취소", @"取消", @"取消" ],
          @"Pilot translations cover the bar controls. English commands and all Stop phrases remain "
          @"available." : @[
              @"명령 막대는 시험 번역을 사용합니다. 영어 명령과 모든 중지 문구를 계속 사용할 수 있습니다.",
              @"命令栏使用试用翻译。英语命令和所有停止短语均可使用。",
              @"指令列使用試用翻譯。仍可使用英文指令和所有停止用語。"
          ],
          @"On-device command recognition" :
              @[ @"기기에서 명령 인식", @"在设备上识别命令", @"在裝置上辨識指令" ],
          @"Accessibility %@   ·   Input Monitoring %@" : @[
              @"손쉬운 사용 %@   ·   입력 모니터링 %@", @"辅助功能 %@   ·   输入监控 %@",
              @"輔助使用 %@   ·   輸入監控 %@"
          ],
          @"ready" : @[ @"준비됨", @"就绪", @"就緒" ],
          @"off" : @[ @"꺼짐", @"已关闭", @"已關閉" ],
          @"Review Earshot in System Settings → Login Items." : @[
              @"시스템 설정 → 로그인 항목에서 Earshot을 확인하세요.",
              @"请在系统设置 → 登录项中查看 Earshot。", @"請在系統設定 → 登入項目中查看 Earshot。"
          ],
          @"Login preference updated." :
              @[ @"로그인 설정을 변경했습니다.", @"已更新登录设置。", @"已更新登入設定。" ],
          @"This shortcut is reserved by macOS. Choose the other shortcut." : @[
              @"macOS에서 사용하는 단축키입니다. 다른 단축키를 선택하세요.",
              @"macOS 已保留此快捷键，请选择另一个。", @"macOS 已保留此快速鍵，請選擇另一個。"
          ],
          @"Shortcut conflict. Choose another shortcut below." : @[
              @"단축키가 충돌합니다. 아래에서 다른 단축키를 선택하세요.",
              @"快捷键冲突。请在下方选择另一个。", @"快速鍵衝突。請在下方選擇另一個。"
          ],
          @"Whisper preview · Check the text, then press Run or Escape." : @[
              @"Whisper 미리보기 · 내용을 확인하고 실행 또는 Esc를 누르세요.",
              @"Whisper 预览 · 请核对文字，然后按运行或 Esc。",
              @"Whisper 預覽 · 請核對文字，然後按執行或 Esc。"
          ],
          @"Muted" : @[ @"음소거됨", @"已静音", @"已靜音" ],
          @"Mic on" : @[ @"마이크 켜짐", @"麦克风已开启", @"麥克風已開啟" ],
          @"Window on" : @[ @"창 공유 중", @"正在共享窗口", @"正在共享視窗" ],
          @"Window off" : @[ @"창 공유 꺼짐", @"未共享窗口", @"未共享視窗" ],
          @"OpenAI · %@ · %@ · %lu s left · %lu frames" : @[
              @"OpenAI · %@ · %@ · %lu초 남음 · %lu프레임", @"OpenAI · %@ · %@ · 剩余 %lu 秒 · %lu 帧",
              @"OpenAI · %@ · %@ · 剩餘 %lu 秒 · %lu 影格"
          ],
          @"Unmute" : @[ @"음소거 해제", @"取消静音", @"取消靜音" ],
          @"Mute" : @[ @"음소거", @"静音", @"靜音" ],
          @"Stop sharing" : @[ @"공유 중지", @"停止共享", @"停止共享" ],
          @"Listening for a question…" : @[ @"질문을 듣고 있습니다…", @"正在聆听问题…", @"正在聆聽問題…" ],
          @"Languages…" : @[ @"언어…", @"语言…", @"語言…" ],
      };
    });
    return strings;
}

static NSString *localized(NSString *english, int language) {
    NSDictionary *strings = translations();
    if (language < 2 || language > 4 || !strings[english])
        return english;
    return strings[english][language - 2];
}
static NSString *ui(NSString *english) { return localized(english, earshot_language(0)); }

static void setupLanguages(void) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = ui(@"Ask Earshot languages");
    alert.informativeText = ui(@"Pilot translations cover the bar controls. English commands and all Stop "
                               @"phrases remain available.");
    NSView *form = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 370, 144)];
    NSArray *titles = @[ @"Bar controls", @"Bar microphone", @"Command phrases", @"Assistant replies" ];
    NSArray *defaults = @[ @"English", @"Dictation language", @"All pilot packs", @"Automatic" ];
    NSMutableArray *menus = [NSMutableArray array];
    for (int i = 0; i < 4; i++) {
        CGFloat y = 110 - 36 * i;
        NSTextField *label = [NSTextField labelWithString:ui(titles[i])];
        label.frame = NSMakeRect(0, y, 150, 24);
        [form addSubview:label];
        NSPopUpButton *menu =
            [[NSPopUpButton alloc] initWithFrame:NSMakeRect(150, y, 220, 26) pullsDown:NO];
        [menu
            addItemsWithTitles:@[ ui(defaults[i]), @"English (US)", @"한국어", @"简体中文", @"繁體中文" ]];
        [menu selectItemAtIndex:earshot_language(i)];
        [menus addObject:menu];
        [form addSubview:menu];
    }
    alert.accessoryView = form;
    [alert addButtonWithTitle:ui(@"Save")];
    [alert addButtonWithTitle:ui(@"Cancel")];
    if (alert.runModal != NSAlertFirstButtonReturn)
        return;
    for (int i = 0; i < 4; i++)
        [prefs() setInteger:[menus[i] indexOfSelectedItem] forKey:languageKeys()[i]];
    [bar orderOut:nil];
    bar = nil;
}
