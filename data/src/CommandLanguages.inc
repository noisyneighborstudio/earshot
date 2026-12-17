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

static NSString *localized(NSString *english, int language) {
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
          @"Languages…" : @[ @"언어…", @"语言…", @"語言…" ],
      };
    });
    if (language < 2 || language > 4 || !strings[english])
        return english;
    return strings[english][language - 2];
}
static NSString *ui(NSString *english) { return localized(english, earshot_language(0)); }

static void setupLanguages(void) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = @"Ask Earshot languages";
    alert.informativeText = @"Pilot translations cover the bar controls. English commands and all Stop "
                            @"phrases remain available.";
    NSView *form = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 370, 144)];
    NSArray *titles = @[ @"Bar controls", @"Bar microphone", @"Command phrases", @"Assistant replies" ];
    NSArray *defaults = @[ @"English", @"Dictation language", @"All pilot packs", @"Automatic" ];
    NSMutableArray *menus = [NSMutableArray array];
    for (int i = 0; i < 4; i++) {
        CGFloat y = 110 - 36 * i;
        NSTextField *label = [NSTextField labelWithString:titles[i]];
        label.frame = NSMakeRect(0, y, 150, 24);
        [form addSubview:label];
        NSPopUpButton *menu =
            [[NSPopUpButton alloc] initWithFrame:NSMakeRect(150, y, 220, 26) pullsDown:NO];
        [menu addItemsWithTitles:@[ defaults[i], @"English (US)", @"한국어", @"简体中文", @"繁體中文" ]];
        [menu selectItemAtIndex:earshot_language(i)];
        [menus addObject:menu];
        [form addSubview:menu];
    }
    alert.accessoryView = form;
    [alert addButtonWithTitle:@"Save"];
    [alert addButtonWithTitle:@"Cancel"];
    if (alert.runModal != NSAlertFirstButtonReturn)
        return;
    for (int i = 0; i < 4; i++)
        [prefs() setInteger:[menus[i] indexOfSelectedItem] forKey:languageKeys()[i]];
    [bar orderOut:nil];
    bar = nil;
}
