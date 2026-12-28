//! Everyday ways of saying things, turned into the few forms that the other rules know: "fire up Paint" is "open Paint", and
//! "notepad kholo" is too. One table, read from top to bottom; the first line that fits counts.
//!
//! A control in the window with exactly these words as its name always comes first, so "mute" still presses a Mute button.

use crate::sense;
use crate::steps::{key_name, number, quoted, starts_step};
use crate::web;
use crate::words::{key, lead, ratio, tail, without_article, words};

/// What there is to talk about right now.
#[derive(Default)]
pub struct Here {
    pub apps: Vec<String>,
    /// Title and program of each open window.
    pub windows: Vec<(String, String)>,
    /// Names of the controls in the window in use, and which of them take text.
    pub names: Vec<String>,
    pub fields: Vec<String>,
    pub browser: bool,
    /// Whether `names` and `fields` are known. Looking costs time, so it is only done when it could matter.
    pub looked: bool,
}

#[derive(Debug, PartialEq)]
pub struct Said {
    pub steps: Vec<String>,
    /// Something the person should know about how it was understood.
    pub note: Option<String>,
}

/// What people call a program, and a part of its real name.
const ALIASES: &[(&str, &str)] = &[
    ("vs code", "visual studio code"), ("v s code", "visual studio code"), ("vscode", "visual studio code"), ("code", "visual studio code"), ("calc", "calculator"), ("ppt", "powerpoint"), ("power point", "powerpoint"),
    ("whats app", "whatsapp"), ("what's app", "whatsapp"), ("note pad", "notepad"), ("vlc player", "vlc media player"), ("powershell", "windows powershell"), ("snip", "snipping tool"), ("ms paint", "paint"),
    ("ms word", "word"), ("ms excel", "excel"), ("explorer", "file explorer"), ("obs", "obs studio"), ("command prompt", "command prompt"), ("cmd", "command prompt"),
];
const MAKERS: &[&str] = &["google", "microsoft", "windows", "adobe", "mozilla"];

// How to read a line: words in order; "a/b" is either, "a_b" two words, "?" at the end may be missing. "@" takes what is
// there: @a a program, @w an open window, @c a control on screen, @s a website, @d a folder Windows knows, @p a settings page,
// @k a key, @n a number, @q a page about something with a switch, @x the name of a file, @m a file, @t words to write, @z a few words to look for, and "@" alone anything. On the right, "; " parts steps, "[Save]" presses that control instead when it
// is there ("[Save]!" is only for when it is), and "(…)" is said to the person.
const TABLE: &[(&str, &str)] = &[
    // What is in a folder
    ("what_is/what's/whats/what_all_is/what_do_i_have/what_files_are/what in/inside the/my? folder called/named? @", "find the folder @; what is in it"),
    ("what_is/what's/whats/what_all_is/what_do_i_have/what_files_are in/inside the/my? @ folder", "find the folder @; what is in it"),
    ("list/show/show_me/tell_me/give_me/see/read what_is/what's/whats/everything/the_files/all_files/all_the_files/files/the_names in/inside the/my? folder called/named? @", "find the folder @; what is in it"),
    ("list/show/show_me/tell_me/give_me/see/read what_is/what's/whats/everything/the_files/all_files/all_the_files/files/the_names in/inside the/my? @ folder", "find the folder @; what is in it"),
    ("list/show/show_me/tell_me/give_me/see/read/check? the? contents/content of the/my? folder called/named? @", "find the folder @; what is in it"),
    ("list/show/show_me/tell_me/give_me/see/read/check? the? contents/content of the/my? @ folder", "find the folder @; what is in it"),
    ("give_me/tell_me/show_me/i_want? a/the? short/quick/brief? summary/overview/description of the/my? folder called/named? @", "find the folder @; summarize what is in it"),
    ("give_me/tell_me/show_me/i_want? a/the? short/quick/brief? summary/overview/description of the/my? @ folder", "find the folder @; summarize what is in it"),
    ("summarize/summarise/describe/explain/sum_up the/my? folder called/named? @", "find the folder @; summarize what is in it"),
    ("summarize/summarise/describe/explain/sum_up the/my? @ folder", "find the folder @; summarize what is in it"),
    ("how_many files/folders/things/items are/are_there/do_i_have in/inside the/my? folder called/named? @", "find the folder @; how many files are in it"),
    ("how_many files/folders/things/items are/are_there/do_i_have in/inside the/my? @ folder", "find the folder @; how many files are in it"),
    ("look/peek/have_a_look/take_a_look into/inside/in/through/at the/my? folder called/named? @", "find the folder @; what is in it"),
    ("look/peek/have_a_look/take_a_look into/inside/in/through/at the/my? @ folder", "find the folder @; what is in it"),
    ("tell_me? what the/my? folder called/named? @ contains/has/holds/has_in_it", "find the folder @; what is in it"),
    ("tell_me? what the/my? @ folder contains/has/holds/has_in_it", "find the folder @; what is in it"),
    ("what does the/my? folder called/named? @ contain/have/hold/have_in_it", "find the folder @; what is in it"),
    ("what does the/my? @ folder contain/have/hold/have_in_it", "find the folder @; what is in it"),
    ("what/what's/anything? is? there? in/inside/under @ folder", "find the folder @; what is in it"),
    ("@ folder me/mein/ke_andar kya hai/h/he", "find the folder @; what is in it"),
    // Finding and opening
    ("find/locate/search_for/look_for and/& open/launch/play the/my? folder called/named? @", "find the folder @; open it"),
    ("find/locate/search_for/look_for and/& open/launch/play the/my? @ folder", "find the folder @; open it"),
    ("find/locate/search_for/look_for and/& open/launch/play/show_me @m", "find the file @; open it"),
    ("find/locate/search_for/look_for the/my? folder called/named? @ and/then/and_then open/show it/that", "find the folder @; open it"),
    ("find/locate/search_for/look_for the/my? @ folder and/then/and_then open/show it/that", "find the folder @; open it"),
    ("find/locate @m and/then/and_then open/launch/play it/that/them", "find the file @; open it"),
    ("open/show/show_me/go_to/go_into/take_me_to/open_up/bring_up the/my? @d folder/directory?", "open @"),
    ("open/show_me/go_to/go_into/take_me_to/open_up/bring_up/get_me_to the/my? folder/directory called/named? @", "find the folder @; open it"),
    ("open/show_me/go_to/go_into/take_me_to/open_up/bring_up/get_me_to the/my? @ folder/directory", "find the folder @; open it"),
    ("open/open_up/play/launch the/my? file/video/song/document/pdf called/named? @", "find the file @; open it"),
    ("open/open_up/play/launch/pull_up/bring_up/show/show_me/let_me_see/put_on/start the/my? @x", "find the file @; open it"),
    ("open/open_up/play/launch/start/put_on/pull_up/bring_up/show/show_me the/my? @ file/document", "find the file @; open it"),
    ("which/what/whose folder is/has/contains/holds the? @x in?", "find the file @"),
    ("@d wala/wali/wale? folder? kholo/khol_do/khol_dijiye/open_karo/dikhao", "open @"),
    ("@ folder/file kholo/khol_do/khol_dijiye/open_karo/dikhao", "find the folder @; open it"),
    ("mera/meri/mere @ dhundo/dhoondo/dhundho/dhoondho/khojo/dhund_do/dhoond_do/find_karo/kahan_hai/kaha_hai/kidhar_hai", "find my @"),
    ("show_me/tell_me where it/that is", "show it in its folder"),
    ("mera/meri/mere @ kholo/khol_do/kholna/khol_dijiye", "open my @"),
    ("check/look_at/go_through the/my? @ folder and say/tell_me/see/list what_is/what's/whats in/inside it", "find the folder @; what is in it"),
    ("list/show/show_me/tell_me/tell/give_me/name me? the_things/things/whatever's/whatever_is/stuff/the_stuff/everything_that's in/inside the/my? @", "find the folder @; what is in it"),
    // The computer
    ("remind_me_of/say/give_me/read_me the/today's/todays? date/today's_date/todays_date", "what is the date"),
    ("remind_me_of/say/give_me/read_me the? time", "what time is it"),
    ("am i running? low on battery/charge/power/juice now?", "how much battery is left"),
    ("is this/it windows 10/11/ten/eleven or? 10/11/ten/eleven?", "what version of windows do i have"),
    ("what time/the_time is/is_it it? now/right_now/please?", "what time is it"),
    ("what's/whats/what_is/tell_me/check/got the time/current_time now/right_now?", "what time is it"),
    ("do you have the time", "what time is it"),
    ("time kya_hua_hai/kya_hai/batao/kya_hua/kya_ho_raha_hai", "what time is it"),
    ("kitne/kitna baje/time/baj hai/hain/hua_hai/hua/gaye/rahe? hai/hain?", "what time is it"),
    ("what's/whats/what_is/tell_me the? date/todays_date/today's_date/day today/now?", "what is the date"),
    ("what day/date is it/today today/now?", "what is the date"),
    ("what_is/what's/whats today", "what is the date"),
    ("today's/todays date/day", "what is the date"),
    ("aaj/aj kya/kaun_sa/konsa/kaunsa date/tarikh/din hai", "what is the date"),
    ("aaj/aj ki? date/tarikh/din kya? hai", "what is the date"),
    ("how_much/how_many charge/juice/power/battery/percent/percentage do_i_have/is_left/have_i_got/is_there/left left?", "how much battery is left"),
    ("is my/the laptop/computer/pc/battery charged/charging/full/low/dead/plugged_in", "how much battery is left"),
    ("battery percentage/level/percent/left/life/charge/check", "how much battery is left"),
    ("battery kitni/kitna/kitne hai/bachi_hai/bacha_hai/percent_hai/baki_hai/left_hai", "how much battery is left"),
    ("is my/the memory/ram full/free/low", "how much memory is free"),
    ("how_much ram/memory am i using/left_with", "how much memory is used"),
    ("which/what windows is this/it", "what version of windows do i have"),
    ("system info/information/specs/details", "what are the specs of my computer"),
    ("what's/whats/what_is/which_app_is/which_program_is/who_is eating/using/hogging/taking/slowing up/down? all? my/the? cpu/processor/memory/ram/computer/pc", "what is using the most memory"),
    ("what's/whats/what_is open/running right_now/now?", "which windows are open"),
    // The file, the clipboard
    ("copy this/that/it/the_text/the_selection/selected_text/the_selected_bit/the_selected_part/the_selected_text/this_bit?", "[Copy]; press ctrl+c"),
    ("copy/paste/save/cut/redo karo/kar_do/kardo/kijiye/karna", "@1"),
    ("paste this/that/it/here/it_here/the_text/what_i_copied/that_here?", "[Paste]; press ctrl+v"),
    ("cut this/that/it/the_text/the_selection/this_text/selected_text/the_selected_bit/the_selected_part/the_selected_text/this_bit?", "[Cut]; press ctrl+x"),
    ("redo that/it/this/what_i_undid/what_i_just_undid/the_last_change?", "[Redo]; press ctrl+y"),
    ("save this/that/it/the_file/this_file/my_work/the_document/this_document/my_file/my_document/changes/the_changes/my_changes/everything? now?", "[Save]; press ctrl+s"),
    ("print this/it/the_page/this_page/the_document/this_document/the_file/this_file", "[Print]; press ctrl+p"),
    ("tab/go/jump/move to the? next field/box", "press tab"),
    ("select/grab/highlight/mark all_of_this/all_the_text/the_whole_text/the_whole_thing/whole_text/everything_here/all_text", "select all"),
    ("sab/sab_kuch/sara/pura select karo/kar_do/kardo", "select all"),
    ("copy everything/all/all_of_it/all_the_text/the_whole_thing/all_of_this", "select all; press ctrl+c"),
    ("undo karo/kar_do/kardo", "undo that"),
    ("press/hit/push/tap/use/click? the @k key/arrow/arrow_key", "press @"),
    ("press/hit/push/tap @k key/arrow/arrow_key?", "press @"),
    ("find/search in/on this/the page/document/file/text", "press ctrl+f"),
    // Moving about
    ("scroll/go/move/jump/get/take_me/bring_me/scroll_all_the_way/go_all_the_way back/right/straight? up? to? the? very? top/start/beginning of? the/this? page/document/file/it?", "press ctrl+home"),
    ("scroll/go/move/jump/get/take_me/bring_me/scroll_all_the_way/go_all_the_way down/right/straight? to? the? very? bottom/end of? the/this? page/document/file/it?", "press ctrl+end"),
    ("scroll all_the_way/completely/right down", "press ctrl+end"),
    ("scroll all_the_way/completely/right up", "press ctrl+home"),
    ("keep/continue scrolling/going down?", "scroll down"),
    ("scroll a_little/a_bit/a_little_bit/slightly/some_more/further/a_little_more down?", "scroll down 2"),
    ("scroll/go/move/head down/downwards/further_down/lower a_little/a_bit/more/a_little_more/a_bit_more? on/down? the/this? page?", "scroll down"),
    ("scroll/go/move/head up/upwards/further_up/higher a_little/a_bit/more/a_little_more/a_bit_more? on/up? the/this? page?", "scroll up"),
    ("neeche/niche/nichay scroll/jao/chalo/karo karo/jao/kar_do?", "scroll down"),
    ("upar/uper/oopar scroll/jao/chalo/karo karo/jao/kar_do?", "scroll up"),
    ("scroll neeche/niche karo/kar_do?", "scroll down"),
    ("scroll upar/uper karo/kar_do?", "scroll up"),
    ("go/take_me/move/get back to the/my? previous/last page", "go back"),
    ("go/take_me/move/get back/to one? a/one/the? page/previous_page/last_page/page_before", "go back"),
    ("previous page", "go back"),
    ("wapas/vapas/peeche/piche jao/chalo/ja/le_chalo/lo", "press alt+left"),
    ("press_the? arrow up/down/left/right once?", "press @1"),
    // Sound
    ("mute/silence/shush/quiet/mute_it/mute_everything/mute_this/mute_my_laptop/mute_audio/be_quiet/silence_the_computer/silence_my_laptop/silence_my_computer", "[Mute]; mute the sound"),
    ("kill/cut/silence the/all? sound/audio/noise", "mute the sound"),
    ("turn/switch the? sound/audio/volume back? on again?", "unmute the sound"),
    ("unmute it/this/everything/audio/my_laptop?", "[Unmute]; unmute the sound"),
    ("make/put/turn/bring/get/set/change/take the? volume/sound to/at/down_to/up_to? @n percent/%?", "set the volume to @"),
    ("volume/sound to/at/up_to/down_to? @n percent/%?", "set the volume to @"),
    ("max/maximum/full/highest volume/sound", "set the volume to 100"),
    ("turn/put/set/crank? the? volume/sound/it up/all_the_way_up/to/on/at? to? the/its? max/maximum/full/highest", "set the volume to 100"),
    ("half volume", "set the volume to 50"),
    ("i can't/cant/can_not/cannot/can_barely/can_hardly hear it/this/anything/that/you/a_thing make_it_louder/turn_it_up/louder?", "volume up"),
    ("it's/its/it_is/that's/thats/this_is/that_is/the_volume_is/volume_is too/so/very/way_too loud/noisy make_it_louder/make_it_quieter/turn_it_up/turn_it_down/louder/quieter?", "volume down"),
    ("it's/its/it_is/that's/thats/this_is/that_is/the_volume_is/volume_is too/so/very/way_too quiet/low/soft/silent make_it_louder/make_it_quieter/turn_it_up/turn_it_down/louder/quieter?", "volume up"),
    ("softer/quieter/lower/not_so_loud", "volume down"),
    ("volume/awaaz/awaz/aawaz/aavaaz/sound thoda/thodi/zara? badhao/badha_do/badhaao/badhado/tez_karo/zyada_karo/up_karo/upar_karo/tej_karo", "volume up"),
    ("volume/awaaz/awaz/aawaz/aavaaz/sound thoda/thodi/zara? kam/kum/dheemi/dheere/down/low/neeche karo/kar_do/kardo", "volume down"),
    ("volume/awaaz/awaz/aawaz/aavaaz/sound band/mute/off karo/kar_do/kardo", "mute the sound"),
    ("mute karo/kar_do/kardo", "mute the sound"),
    ("unmute karo/kar_do/kardo", "unmute the sound"),
    ("awaaz/awaz/aawaz/sound chalu/on/wapas_chalu karo/kar_do/kardo", "unmute the sound"),
    // Music
    ("pause/pause_it/pause_this/pause_that/pause_playback/play_pause/stop_playing/stop_playback/hold_the_music", "[Pause]; pause the music"),
    ("play/resume/play_it/resume_playing/unpause/continue_playing/play_some_music/play_music/start_the_music/keep_playing", "[Play]; play the music"),
    ("skip/skip_it/skip_this/skip_this_one/skip_this_track/skip_this_song/skip_the_song/skip_track/skip_ahead/next_song/next_track/next_one/play_the_next_one/play_next/change_the_song", "[Skip]; next song"),
    ("go_back/back/return to? the? last/previous song/track/one/tune", "previous song"),
    ("play the? last/previous song/track/one/tune again?", "previous song"),
    ("gaana/gana/gaane/music/song/video roko/rok_do/rokdo/band_karo/band_kar_do/pause_karo/stop_karo", "pause the music"),
    ("gaana/gana/gaane/music/song/video chalao/chala_do/bajao/baja_do/shuru_karo/play_karo/chalu_karo", "play the music"),
    ("agla/agli/next gaana/gana/song/track/wala chalao/bajao/lagao/chala_do/laga_do/karo?", "next song"),
    ("pichla/pichhla/pichli/previous gaana/gana/song/track/wala chalao/bajao/lagao/chala_do/laga_do/karo?", "previous song"),
    // The whole computer
    ("lock/lock_it/lock_up/lock_everything/lock_this/lock_this_computer/lock_the_laptop/lock_my_laptop/lock_my_screen/lock_down", "[Lock]; lock the computer"),
    ("screen/computer/laptop/pc ko? lock karo/kar_do/kardo/kar_dijiye/kijiye", "lock the computer"),
    ("screenshot/screen_shot/capture/snip/snap this/it/my_screen/the_screen/this_screen/the_whole_screen/my_whole_screen?", "take a screenshot"),
    ("take/grab/get/make/capture a/me_a/another? screenshot/screen_shot/screen_grab/screengrab/screen_capture/snip/picture_of_the_screen/picture_of_my_screen of? this/it/my_screen/the_screen/this_screen?", "take a screenshot"),
    ("screenshot lo/le_lo/lelo/lijiye/khicho", "take a screenshot"),
    ("minimize/minimise/hide/put_away all/everything/all_windows/all_the_windows/all_my_windows/every_window/all_of_them", "show the desktop"),
    ("clear the/my desktop/screen_of_windows", "show the desktop"),
    ("go_to/take_me_to/get_me_to/back_to/go_back_to the desktop", "show the desktop"),
    ("put/bring/get/return the/this window back? to its/the/a? normal/old/original/previous size", "restore this window"),
    ("shrink/drop/send this/the/it window? down? to_the_taskbar", "minimize this window"),
    ("minimize/minimise/hide what/whatever i'm/i_am looking_at", "minimize this window"),
    ("switch/go/jump/flip/move back/over? to my @w window/app/tab?", "switch to @"),
    // Windows
    ("minimize/minimise/hide/put_away this/it/that/the_window/this_window/that_window/this_one/current_window/the_current_window/this_app", "minimize this window"),
    ("make/get/let/have this/it/that/the_window/this_window/this_one fill_the_whole_screen/fill_up_the_screen/full_size/full_screen/fullscreen/bigger/larger/big/maximized/maximised/as_big_as_possible/fill_the_screen", "maximize this window"),
    ("make/get this/it/that/the_window/this_window smaller/small/normal_size/normal/its_normal_size/back_to_normal", "restore this window"),
    ("maximize/maximise/enlarge/expand/blow_up this/it/that/the_window/this_window/this_one", "maximize this window"),
    ("close/shut/quit/exit/kill/shut_down that/this/it/this_one/that_one/this_window/that_window/the_window/this_app/that_app/this_program/that_program/the_app/the_program again/now?", "close this window"),
    ("window/ise/isko/yeh/ye chhota/chota/minimize karo/kar_do/kardo", "minimize this window"),
    ("window/ise/isko/yeh/ye bada/maximize karo/kar_do/kardo", "maximize this window"),
    ("window/ise/isko/yeh/ye band/close karo/kar_do/kardo", "close this window"),
    ("tab band/close karo/kar_do/kardo", "close the tab"),
    ("naya/nayi/new tab kholo/khol_do/open_karo", "new tab"),
    ("go/go_back/switch/switch_back/switch_over/jump/jump_back/move/change/take_me/take_me_back/flip/return/get_back/head_back to/over_to the/my? @w window/app/tab/program?", "switch to @"),
    ("bring/pull/get the/my? @w window/app/tab/program? to_the_front/up/back/forward/to_front/back_up/in_front/here", "switch to @"),
    ("minimize/minimise/hide/put_away/tuck_away the/my? @w window/app/program?", "minimize @"),
    ("maximize/maximise/enlarge the/my? @w window/app/program?", "maximize @"),
    ("make/get the/my? @w window/app/program? full_size/full_screen/fullscreen/bigger/larger/maximized/maximised/fill_the_screen", "maximize @"),
    ("activate/focus/focus_on/show/show_me/bring_up/pull_up/see/put_me_in/raise the/my? @w window/app/tab/program?", "switch to @"),
    ("shut/exit/quit/kill/close/close_down/shut_down/get_rid_of/terminate the/my? @w window/app/program?", "close @"),
    ("@w band/close karo/kar_do/kardo/kijiye/kar_dijiye", "close @"),
    ("@a band/close karo/kar_do/kardo/kijiye/kar_dijiye", "close @"),
    // Controls in the window
    ("send/submit it/this/that/the_message/this_message/the_mail/the_email/this_email/this_mail? now/off?", "[Send]!"),
    ("delete/remove/trash/bin it/this/that/this_one/that_one/this_message/this_email?", "[Delete]!"),
    ("cancel/dismiss this/it/that/the/this_dialog/the_dialog/this_box/this_window/the_box/the_popup/this_popup/it_please? dialog/box/popup/window?", "[Cancel]!"),
    ("buy/order/purchase/get it/this/that/this_one/that_one/these/this_item/them? now?", "[Buy now]!"),
    ("add/put this/it/that/these/this_one/this_item/one? to/in/into my/the? cart/basket/trolley/bag", "[Add to cart]!"),
    ("push/press/hit/tap/click/use/smash/select/touch on? the? @c button/link/checkbox/tab/option/icon/field? at_the_top/at_the_bottom/up_there/over_there/on_the_left/on_the_right/there/up_top?", "click \"@\""),
    ("push/press/hit/tap/click/use/select/touch on? the? button/link/one/option/thing/icon/tab/checkbox called/named/labelled/labeled/that_says/saying/marked/which_says/with_the_name/with @c on_it?", "click \"@\""),
    ("make/turn/set/format this/it/that/the_text/this_text/the_selection/my_text/everything/the_word/this_word in/into? @c now/too?", "click \"@\""),
    ("@c this/it/that/the_text/this_text/the_selection/this_word/this_line/this_part/my_text", "click \"@\""),
    ("apply/activate/use/add/do/trigger/enable the? @c button/formatting/style/to_this/to_it/to_the_text?", "click \"@\""),
    ("open/follow/visit/view/show/show_me/go_to/go_back_to/take_me_to/take_me_back_to/bring_me_to/check_out/see/check the? @c page/link/section/tab/menu/item/please", "click \"@\""),
    ("@c dabao/daba_do/dabaao/dabado/click_karo/pe_click_karo/par_click_karo/button_dabao/ka_button_dabao/select_karo/press_karo/karo/kar_do/kardo", "click \"@\""),
    ("press/hit/push/tap the? @k button", "press @"),
    ("click/tap/go/get into/in/inside the/my? @c box/field?", "click \"@\""),
    // Writing down word for word
    ("write/jot/note/take/type/put this/it? down/this_down/out/in_the_text/the_words/the_word/the_following/exactly/out_the_word/out_the_words/out_the_following @t", "=type"),
    ("dictate @t", "=type"),
    ("type/write the word/words/text/phrase/sentence/following/line @t", "=type"),
    // Settings
    ("open/show/show_me/go_to/take_me_to/bring_up/launch the/my? settings/system_settings/windows_settings/computer_settings/control_panel/settings_app", "[Settings]; open windows settings"),
    ("settings kholo/khol_do/open_karo/dikhao", "open windows settings"),
    ("change/adjust/open/see/check/edit/fix/look_at/manage/configure/set_up/view/get_to/show_me/go_to/take_me_to my/the? @p settings/setting/options/preferences/configuration", "open @ settings"),
    ("change/set/pick/replace/switch/update my/the/a/a_new? desktop? wallpaper/background/desktop_background/desktop_picture/background_picture to_something_else?", "open background settings"),
    ("connect/pair/add/link to/with/up? a/my/the/some/new/a_new? bluetooth/wireless? headphones/headset/earphones/earbuds/airpods/speaker/speakers/bluetooth_device/bluetooth_speaker/bluetooth_headphones/device", "open bluetooth settings"),
    ("turn/switch/put on/off/back_on? the/my? @q on/off/back_on?", "(I cannot switch that myself yet, so I open its settings page.) open @ settings"),
    ("enable/disable/activate/deactivate/toggle the/my? @q mode?", "(I cannot switch that myself yet, so I open its settings page.) open @ settings"),
    ("@q on/off/chalu/band karo/kar_do/kardo?", "(I cannot switch that myself yet, so I open its settings page.) open @ settings"),
    ("make/turn/set/get my/the/this? screen/display/monitor brighter/dimmer/darker/lighter/less_bright/up/down/brightness", "(I cannot set the brightness myself yet, so I open its settings page.) open display settings"),
    ("change/set/adjust/increase/decrease/lower/raise/reduce/turn_up/turn_down my/the? screen/display/monitor? resolution/brightness/scaling/refresh_rate/size", "open display settings"),
    ("uninstall/remove/delete a/an/some? program/app/programs/apps/software/application", "open apps settings"),
    ("change/set/pick/choose my/the/a? default browser/app/apps/browser_app/program/programs", "open default apps settings"),
    ("check/look/search for/if_there_are any/new/windows/some? updates/update/windows_updates/system_updates/windows_update", "open windows update"),
    ("update my/the/this? windows/computer/pc/laptop/system", "open windows update"),
    ("add/set_up/connect/install to? a/my/the/a_new? printer", "open printer settings"),
    // Websites and searches
    ("google/youtube par/pe/me/mein @ search_karo/dhundo/dhoondo/khojo/search_kar_do/search_kardo/chalao/dekho/lagao/chala_do", "search @1 for @"),
    ("@ google/youtube par/pe/me/mein search_karo/dhundo/dhoondo/khojo/search_kar_do/search_kardo/chalao/dekho/lagao/chala_do", "search @1 for @"),
    ("put/stick/throw/find_me/get_me on/some/up? @ on/from youtube", "search youtube for @"),
    // Opening
    ("@o kholo/khol_do/khol_dijiye/kholdo/kholiye/start_kar_do/start_kardo/open_kardo/chalu_karo/chalu_kar_do/chalao/chala_do/start_karo/open_karo/open_kar_do/shuru_karo/launch_karo/par_jao/pe_jao/par_le_chalo", "open @"),
    ("abre/abrir/ouvre/ouvrir/lance/öffne/starte/apri/abra @o", "open @"),
    ("i need/want/require/would_like/wanna_use/feel_like_using the/my? @a app/program/now?", "open @"),
    ("i want/need/would_like/have to? use/work_in/work_with/work_on/play/see/be_in/be_on/get_into/get_on/go_on/go_to/visit/open/check/look_at/start/launch/run the/my? @o app/program/website/now?", "open @"),
    ("get/have/put me/us? the/my? @a running/started/open/going/up/up_and_running/launched/for_me/on/on_the_screen", "open @"),
    ("run/launch/start/open/open_up/fire_up/start_up/boot_up/bring_up/pull_up/spin_up/load/load_up/switch_on/turn_on/get/get_me/use/give_me/i'd_like/i_would_like/i'll_have/show_me/let_me_use/let_me_see/crank_up/boot/begin/access/execute/go_to/take_me_to/put_on/throw_open/pop_open the/my/up/a/an/a_new/a_fresh/another? @a app/program/application/for_me/up/please/window?", "open @"),
    ("open/open_up/show_me/see/check/pull_up/bring_up/take_me_to/go_to/load/load_up/i_need/i_want/get_me/get_me_to/give_me/visit/head_over_to/jump_to/hop_on/get_on/get_on_to the/my? @o website/site/page/homepage/folder/now/please?", "open @"),
    ("switch/go/change/jump/move to/over_to the/my? @a app/program/window?", "open @"),
    ("the/my/a/an/a_new/a_fresh? @a app/program/please?", "open @"),
    ("youtube/spotify/amazon/flipkart/wikipedia/github/reddit search? for? @z", "=site"),
];

/// Only while a web browser is in front.
const BROWSER: &[(&str, &str)] = &[
    ("reopen/open/restore/bring_back/get_back/undo the/my? last/most_recent? closed/closing? tab/tab_i_closed/tab_i_just_closed/tab_i_shut/tab_i_just_shut/tab_again/tab_back", "press ctrl+shift+t"),
    ("open/start/launch/give_me/make a/another? new/another/fresh? window", "press ctrl+n"),
    ("open/start/launch/give_me/go a/an/into/another/a_new? incognito/private/inprivate window/mode/tab/browsing?", "press ctrl+shift+n"),
    ("open/start/launch/give_me/make a/another/me_a? new/another/fresh/blank/empty tab", "press ctrl+t"),
    ("close/shut/kill/get_rid_of this/the/that/current/this_current tab/page", "press ctrl+w"),
    ("full_screen/fullscreen/go_full_screen/go_fullscreen/make_it_full_screen/full_screen_mode/enter_full_screen/make_this_full_screen", "press f11"),
    ("bookmark/favourite/favorite/star this/it/the? page/site/tab/website?", "press ctrl+d"),
    ("save this page to_my/to/in bookmarks/favourites/favorites", "press ctrl+d"),
    ("open/show/show_me/see/check my/the? browsing? history", "press ctrl+h"),
    ("open/show/show_me/see/check my/the? browser? downloads_list/download_list/downloaded_files", "press ctrl+j"),
];

const DOTTED: &[&str] = &["exe", "msi", "bat", "cmd", "ps1"];

fn bare(w: &str) -> String {
    w.trim_matches(|c: char| matches!(c, ',' | '.' | '!' | '?' | ':' | ';' | '"' | '\u{201C}' | '\u{201D}')).to_lowercase().replace('\u{2019}', "'")
}

/// The words with where each begins and ends.
fn cut(s: &str) -> Vec<(usize, usize, String)> {
    s.split_whitespace().map(|w| (w.as_ptr() as usize - s.as_ptr() as usize, w)).map(|(at, w)| (at, at + w.len(), bare(w))).collect()
}

/// Where `alternative` ("take_me_to") ends when it begins at `at`.
fn takes(all: &[(usize, usize, String)], at: usize, alternative: &str) -> Option<usize> {
    let mut n = at;
    for w in alternative.split('_') {
        if all.get(n)?.2 != w {
            return None;
        }
        n += 1;
    }
    Some(n)
}

struct Fit {
    /// What "@" took, as it was said.
    took: String,
    /// The first word that had a choice, for the few lines that need to know which it was.
    first: String,
}

/// Does the whole of `s` fit the pattern? `good` turns what "@" would take into what it means, or says no.
fn fit(s: &str, all: &[(usize, usize, String)], pattern: &[&str], good: &dyn Fn(&str, &str) -> Option<String>) -> Option<Fit> {
    fn walk(s: &str, all: &[(usize, usize, String)], at: usize, pattern: &[&str], took: Option<String>, first: Option<String>, good: &dyn Fn(&str, &str) -> Option<String>) -> Option<Fit> {
        let Some((p, rest)) = pattern.split_first() else {
            return (at == all.len()).then(|| Fit { took: took.unwrap_or_default(), first: first.unwrap_or_default() });
        };
        if let Some(kind) = p.strip_prefix('@') {
            // The shortest that lets the rest fit: "the claude folder" is not "the claude folder folder".
            return (at + 1..=all.len()).find_map(|end| {
                let said = s[all[at].0..all[end - 1].1].trim_end_matches(['.', '!', '?', ',', ';', ':']);
                walk(s, all, end, rest, Some(good(kind, said)?), first.clone(), good)
            });
        }
        let (options, maybe) = p.strip_suffix('?').map_or((*p, false), |o| (o, true));
        // The longest first: "open up" before "open".
        let mut hits: Vec<(&str, usize)> = options.split('/').filter_map(|o| Some((o, takes(all, at, o)?))).collect();
        hits.sort_by_key(|h| std::cmp::Reverse(h.1));
        let hit = hits.into_iter().find_map(|(o, end)| {
            let first = first.clone().or_else(|| options.contains('/').then(|| o.replace('_', " ")));
            walk(s, all, end, rest, took.clone(), first, good)
        });
        hit.or_else(|| if maybe { walk(s, all, at, rest, took, first, good) } else { None })
    }
    walk(s, all, 0, pattern, None, None, good)
}

/// The full name of the program that is meant. Strict: "help" is not "Get Help".
pub fn program(said: &str, apps: &[String]) -> Option<String> {
    let said = key(without_article(said));
    let said = tail(&said, &["app", "program", "application"]).filter(|(r, _)| !r.is_empty()).map_or(said.as_str(), |(r, _)| r).to_string();
    if said.is_empty() {
        return None;
    }
    // "Microsoft Word" where it is only called Word.
    let brief = lead(&said, MAKERS).map(|(_, r)| r.to_string()).filter(|r| !r.is_empty());
    let wants = [said.clone()].into_iter().chain(ALIASES.iter().filter(|a| key(a.0) == said).map(|a| a.1.to_string())).chain(brief);
    let joined = |t: &str| t.replace(' ', "");
    let short = |a: &str| key(lead(a, MAKERS).filter(|(_, r)| !r.is_empty()).map_or(a, |(_, r)| r));
    wants.into_iter().find_map(|w| {
        let is = |f: &dyn Fn(&str) -> bool| apps.iter().find(|a| f(a)).cloned();
        is(&|a| joined(&key(a)) == joined(&w)).or_else(|| is(&|a| joined(&short(a)) == joined(&w))).or_else(|| {
            // The beginning of one name, unless another program has that word too: then it is asked which one.
            let has = |a: &&String| crate::words::has_run(&words(a), &words(&w));
            is(&|a| short(a).starts_with(&format!("{w} "))).filter(|_| apps.iter().filter(has).count() == 1)
        })
    })
}

/// An open window by its program or by whole words of its title.
fn open_window(said: &str, here: &Here) -> Option<String> {
    let said = key(without_article(said));
    let want = words(&said);
    let full = ALIASES.iter().find(|a| key(a.0) == said).map(|a| words(a.1));
    if want.is_empty() || ["window", "app", "it", "this", "that", "top", "bottom", "back"].contains(&said.as_str()) {
        return None;
    }
    let has = |t: &str, w: &[String]| crate::words::has_run(&words(t), w);
    here.windows.iter().find(|(title, app)| key(app) == said || has(title, &want) || full.as_ref().is_some_and(|f| has(title, f))).map(|(title, app)| if key(app) == said { app.clone() } else { title.replace('"', " ") })
}

fn control(said: &str, here: &Here) -> Option<String> {
    let said = key(said);
    // Two of one name: other rules tell them apart, by "button" or "menu" for one.
    let mut all = here.names.iter().filter(|n| key(n) == said);
    all.next().filter(|_| all.next().is_none()).map(|n| n.replace('"', " "))
}

fn field(said: &str, here: &Here) -> Option<String> {
    let said = said.trim().trim_end_matches(['.', '!', '?']);
    let said = tail(said, &["field", "box"]).map_or(said, |(r, _)| r);
    let said = key(without_article(said));
    here.fields.iter().find(|n| key(n) == said).map(|n| n.replace('"', " "))
}

/// "Kesariya.mp3": a file by its ending, and not one that runs something.
fn dotted(said: &str) -> bool {
    let end = said.rsplit_once('.').map(|(name, end)| (name.trim(), end.to_lowercase()));
    end.is_some_and(|(name, end)| !name.is_empty() && web::is_file_ending(&end) && !DOTTED.contains(&end.as_str()))
}

fn means(kind: &str, said: &str, here: &Here) -> Option<String> {
    let place = |s: &str| web::folder_name(s).or_else(|| web::folder_name(without_article(s)));
    let sure = Some(said.to_string()).filter(|s| !s.contains('"'));
    match (kind, here) {
        ("n", _) => number(said).filter(|n| *n <= 100).map(|n| n.to_string()),
        ("k", _) => key_name(said).or_else(|| key_name(said.trim_start_matches("the "))),
        ("p", _) => web::page_name(said).map(Into::into),
        // Something to look for, not a sentence.
        ("z", _) => sure.filter(|s| !words(s).is_empty() && words(s).len() <= 5 && !s.contains(',') && !web::chatter(s)),
        ("t", _) => sure.filter(|s| !words(s).is_empty()),
        // Only what has a switch: "turn off the sound" is something else.
        ("q", _) => {
            const SWITCHES: &[&str] = &["wifi", "wi-fi", "wi fi", "wireless", "bluetooth", "night light", "hotspot", "mobile hotspot", "vpn", "dark mode", "notification", "notifications", "touchpad"];
            let there = control(said, here).is_some();
            if there || !SWITCHES.iter().any(|w| w.eq_ignore_ascii_case(said)) { None } else { web::page_name(said).map(Into::into) }
        }
        // On a web page "find red shoes and open it" is about the page.
        ("m", h) if h.browser && !dotted(said) && !crate::know::paper(said) => None,
        ("s", _) => web::site_name(said).map(Into::into),
        // "Show the desktop" is about the windows in front of it.
        ("d", _) => place(said).filter(|p| *p != "Desktop").map(Into::into),
        ("x", _) => sure.filter(|s| dotted(s) && !s.contains(['/', '\\', ':'])),
        ("a", h) => program(said, &h.apps),
        ("w", h) => open_window(said, h),
        // Without having looked, it may be there.
        ("c", h) if !h.looked => sure.filter(|s| words(s).len() <= 6),
        ("c", h) => control(said, h),
        ("o", h) => {
            let page = tail(said, &["settings"]).and_then(|(r, _)| web::page_name(r)).map(|p| format!("{p} settings"));
            program(said, &h.apps).or_else(|| web::site_name(said).map(Into::into)).or_else(|| place(said).map(|p| format!("the {p} folder"))).or(page)
        }
        // A name, not another step.
        _ => sure.filter(|s| !words(s).is_empty() && words(s).len() <= 8 && sense::one_part(s) && !["it", "that", "this", "a", "the"].contains(&key(s).as_str()) && !words(s).last().is_some_and(|w| ["menu", "button", "tab", "dialog", "link", "window", "explorer", "manager"].contains(&w.as_str()))),
    }
}

/// Politeness and hesitation that `sense::tidy` leaves alone because a control could be called that.
const BEFORE: &[&str] = &[
    "please", "plz", "pls", "kindly", "just", "now", "then", "and", "so", "um", "uh", "uhh", "umm", "hey", "hi", "yo", "ok", "okay", "alright", "well", "yes", "yeah", "yep", "sure", "like", "quickly", "actually", "maybe", "listen",
    "can you", "could you", "would you", "will you", "can u", "could u", "can you please", "would you please", "could you please", "do me a favour and", "do me a favor and", "go ahead and", "i want you to", "i need you to", "i'd like you to", "i would like you to",
    "let's", "lets", "let us", "i want to", "i wanna", "i need to", "i'd like to", "i would like to", "i'd love to", "time to", "help me", "try to", "zara", "bhai", "yaar", "arre", "abhi", "you can", "you may", "can i", "could i", "may i", "could i please", "okay so", "hmm", "let me", "i think you should", "is there any way you could", "any chance you could", "any chance you can", "why don't you", "how about you", "go on and",
];
const AFTER: &[&str] = &[
    "please", "plz", "pls", "for me", "real quick", "quickly", "right now", "right away", "now", "thanks", "thank you", "thanks a lot", "i guess", "if you can", "if you could", "if possible", "will you", "would you", "can you", "again please", "if you would", "would you please", "for a second", "for a sec",
    "for now", "when you get a sec", "when you get a chance", "when you get a minute", "when you have a moment", "when you can", "when you're ready", "once you're done", "immediately", "at once", "asap", "yaar", "bhai", "na", "mate", "buddy",
];

/// Without small words around it. What is to be written or looked for keeps them.
pub fn trimmed(s: &str) -> &str {
    let mut s = s.trim().trim_end_matches(['.', '!', '?', ' ']);
    while let Some((_, rest)) = lead(s, BEFORE).filter(|(_, r)| !r.trim_matches([',', ' ', '.', '!']).is_empty()) {
        s = rest.trim_start_matches([',', ' ', '.', '!']);
    }
    if lead(s, &["type", "write", "enter", "dictate", "search", "google", "look up", "look for", "find"]).is_none() {
        // "Buy now" and "OK" are names of buttons.
        let click = lead(s, &["click", "press", "tap", "hit", "push", "select", "choose", "tick", "check", "double click", "right click"]).is_some();
        while let Some((rest, _)) = tail(s, if click { &["please", "thanks", "thank you", "for me"] } else { AFTER }).filter(|(r, _)| !r.trim_matches([',', ' ']).is_empty()) {
            s = rest.trim_end_matches([',', ' ', '.', '!']);
        }
    }
    s
}

/// The Devanagari of the commonest words, written the way the table has them.
fn latin(s: &str) -> Option<String> {
    const WORDS: &[(&str, &str)] = &[
        ("खोलो", "kholo"), ("खोल", "khol"), ("दो", "do"), ("बंद", "band"), ("बन्द", "band"), ("करो", "karo"), ("कर", "kar"), ("आवाज", "awaaz"), ("बढाओ", "badhao"), ("बढा", "badha"), ("कम", "kam"), ("म्यूट", "mute"), ("वॉल्यूम", "volume"), ("वाल्यूम", "volume"),
        ("नोटपैड", "notepad"), ("क्रोम", "chrome"), ("यूट्यूब", "youtube"), ("पेंट", "paint"), ("कैलकुलेटर", "calculator"), ("वर्ड", "word"), ("एक्सेल", "excel"), ("स्पॉटिफाई", "spotify"), ("व्हाट्सएप", "whatsapp"), ("जीमेल", "gmail"), ("गूगल", "google"), ("सेटिंग्स", "settings"),
        ("गाना", "gaana"), ("गाने", "gaane"), ("संगीत", "music"), ("रोको", "roko"), ("चलाओ", "chalao"), ("बजाओ", "bajao"), ("अगला", "agla"), ("पिछला", "pichla"), ("नीचे", "neeche"), ("ऊपर", "upar"), ("स्क्रॉल", "scroll"), ("स्क्रीन", "screen"), ("लॉक", "lock"),
        ("वापस", "wapas"), ("जाओ", "jao"), ("बैटरी", "battery"), ("कितनी", "kitni"), ("कितने", "kitne"), ("बजे", "baje"), ("है", "hai"), ("हैं", "hain"), ("फोल्डर", "folder"), ("में", "mein"), ("क्या", "kya"), ("मेरा", "mera"), ("मेरी", "meri"), ("ढूंढो", "dhundo"), ("ढूँढो", "dhundo"),
        ("पर", "par"), ("सर्च", "search"), ("समय", "time"), ("टाइम", "time"), ("आज", "aaj"), ("तारीख", "tarikh"), ("दिन", "din"), ("कौन", "kaun"), ("सा", "sa"), ("डाउनलोड", "downloads"), ("स्क्रीनशॉट", "screenshot"), ("लो", "lo"), ("दीजिए", "dijiye"), ("दीजिये", "dijiye"), ("कीजिए", "kijiye"), ("दे", "de"), ("दबाओ", "dabao"), ("कॉपी", "copy"), ("पेस्ट", "paste"), ("सेव", "save"), ("टैब", "tab"), ("नया", "naya"), ("विंडो", "window"),
    ];
    if !s.chars().any(|c| ('\u{900}'..='\u{97F}').contains(&c)) {
        return None;
    }
    // A dot below is written in two ways, and left out as often.
    let plain = |w: &str| w.chars().filter(|c| *c != '\u{93C}').map(|c| match c { '\u{95C}' => 'ड', '\u{95D}' => 'ढ', '\u{95B}' => 'ज', '\u{95E}' => 'फ', c => c }).collect::<String>().trim_matches(['।', '.', '!', '?', ',']).to_string();
    let out: Vec<String> = s.split_whitespace().map(|w| plain(w)).map(|w| WORDS.iter().find(|x| x.0 == w).map_or(w, |x| x.1.into())).collect();
    Some(out.join(" "))
}

/// Words that ask for something to be made up, which only a model can do.
pub fn compose(s: &str) -> bool {
    const KINDS: &[&str] = &[
        "email", "mail", "letter", "essay", "poem", "haiku", "story", "script", "program", "function", "application", "message", "report", "summary", "article", "speech", "song", "joke", "reply", "post", "caption", "resume", "cv", "paragraph", "list", "review", "bio", "code", "note",
    ];
    let Some((_, rest)) = lead(crate::steps::polite(s), &["write", "draft", "compose", "generate"]) else { return false };
    if rest.starts_with(['"', '\u{201C}', '\'']) {
        return false;
    }
    let Some((_, rest)) = lead(rest, &["me an", "me a", "me some", "an", "a", "some"]) else { return false };
    words(rest).iter().take(4).any(|w| KINDS.contains(&w.as_str()))
}

/// Turns the right side of a line into steps.
fn say(out: &str, f: &Fit, here: &Here) -> Option<Said> {
    let (note, out) = match out.strip_prefix('(').and_then(|o| o.split_once(") ")) {
        Some((n, rest)) => (Some(n.to_string()), rest),
        None => (None, out),
    };
    let steps = |list: Vec<String>| Some(Said { steps: list, note: note.clone() });
    match out {
        "=type" => return Some(Said { steps: vec![format!("type \"{}\"", f.took)], note }).filter(|_| !f.took.contains('"')),
        "=site" => return steps(vec![format!("search {} for {}", f.first, f.took)]),
        "@1" => return plain(&f.first, here).or_else(|| steps(vec![f.first.clone()])),
        _ => {}
    }
    let mut parts: Vec<&str> = out.split("; ").collect();
    if let Some((name, only)) = parts[0].strip_prefix('[').and_then(|p| p.split_once(']')) {
        match control(name, here) {
            Some(name) => return steps(vec![format!("click \"{name}\"")]),
            None if only != "!" => {
                parts.remove(0);
            }
            None if here.looked => return None,
            None => parts = vec!["click \"?\""],
        }
    }
    steps(parts.into_iter().map(|p| p.replace("@1", &f.first).replace('@', &f.took)).collect())
}

/// The same with several things: "open Word, Excel and my downloads", "bold, italic and underline".
fn several(s: &str, here: &Here) -> Option<Said> {
    let steps = |steps| Some(Said { steps, note: None });
    let (verb, rest) = lead(s, &["open up", "open", "launch", "start", "run", "load", "bring up", "fire up", "get", "close"]).unwrap_or(("", s));
    let rest = rest.split_once(':').filter(|(a, _)| words(a).iter().any(|w| ["apps", "programs", "things", "sites", "websites", "folders"].contains(&w.as_str()))).map_or(rest, |(_, b)| b.trim());
    let rest = lead(rest, &["both"]).map_or(rest, |(_, r)| r);
    let also = |p: &'_ str| -> usize { lead(p, &["also", "then"]).map_or(0, |(_, r)| p.len() - r.len()) };
    if !rest.contains(',') && !rest.to_lowercase().contains(" and ") {
        return None;
    }
    let parts: Vec<&str> = rest.split(',').flat_map(|p| {
        let p = p.trim();
        let p = lead(p, &["and then", "and", "then"]).map_or(p, |(_, r)| r);
        let low = p.to_ascii_lowercase();
        match low.find(" and ") {
            Some(at) => vec![&p[..at], &p[at + 5 + also(&p[at + 5..])..]],
            None => vec![p],
        }
    }).map(str::trim).filter(|p| !p.is_empty()).collect();
    if !(2..=6).contains(&parts.len()) {
        return None;
    }
    let one = |p: &&str| -> Option<String> {
        let p = without_article(p);
        match verb {
            "" => means("c", p, here).map(|n| format!("click \"{n}\"")),
            "close" => means("w", p, here).map(|n| format!("close {n}")),
            _ => means("o", lead(p, &["open"]).map_or(p, |(_, r)| r), here).map(|n| format!("open {n}")),
        }
    };
    steps(parts.iter().map(one).collect::<Option<Vec<_>>>()?)
}

/// "Put Asha in the name field", "set the title to Holiday", "name: Asha": fields by name, in many orders.
fn filling(s: &str, here: &Here) -> Option<Said> {
    let quote = |t: &str| Some(crate::steps::unquote(t).trim().to_string()).filter(|t| !t.is_empty() && !t.contains('"'));
    let known = |f: &str| if here.looked { field(f, here) } else { Some(f.to_string()).filter(|f| !f.is_empty() && words(f).len() <= 6) };
    let done = |steps: Vec<String>| Some(Said { steps, note: None });
    let put = |f: &str, t: &str| Some(format!("type \"{}\" in \"{}\"", quote(t)?, known(f)?));
    let set = |f: &str, t: &str| Some(format!("replace the text in \"{}\" with \"{}\"", known(f)?, quote(t)?));
    let low = s.to_ascii_lowercase();
    // Where to part it, from the end: what is written may hold the same word.
    let at = |w: &str| low.rfind(w).map(|i| (s[..i].trim(), s[i + w.len()..].trim()));
    let first = |w: &str| low.find(w).map(|i| (s[..i].trim(), s[i + w.len()..].trim()));
    if !quoted(s).is_empty() {
        return None;
    }
    if let Some((_, rest)) = lead(s, &["type", "write", "enter", "put", "insert", "add"]) {
        // "Type Asha in name and Report in title"
        let low = rest.to_ascii_lowercase();
        if let Some(i) = low.find(" and ") {
            let two = |p: &str| {
                let p = lead(p, &["type", "write", "enter", "put", "insert", "add"]).map_or(p, |(_, r)| r);
                let l = p.to_ascii_lowercase();
                let (i, n) = [" into ", " in ", " to "].iter().filter_map(|w| l.rfind(w).map(|i| (i, w.len()))).max()?;
                put(&p[i + n..], &p[..i])
            };
            if let (Some(a), Some(b)) = (two(&rest[..i]), two(&rest[i + 5..])) {
                return done(vec![a, b]);
            }
        }
    }
    if let Some((verb, rest)) = lead(s, &["put", "insert", "add", "stick", "drop", "place"]) {
        let rest = lead(rest, &["the text", "the words", "the word", "in the text"]).map_or(rest, |(_, r)| r);
        let l = rest.to_ascii_lowercase();
        let (i, n) = [" into ", " in ", " to ", " as "].iter().filter_map(|w| l.rfind(w).map(|i| (i, w.len()))).max()?;
        return done(vec![put(&rest[i + n..], &rest[..i])?]).filter(|_| !verb.is_empty());
    }
    if lead(s, &["fill in", "fill", "fill out", "complete"]).is_some() {
        let (f, t) = first(" with ")?;
        let f = lead(f, &["fill in", "fill out", "fill", "complete"])?.1;
        return done(vec![put(f, t)?]);
    }
    if lead(s, &["in", "into", "for"]).is_some() {
        let (f, t) = [" type ", " write ", " put ", " enter "].iter().filter_map(|w| first(w)).min_by_key(|(f, _)| f.len())?;
        return done(vec![put(lead(f, &["into", "in", "for"])?.1.trim_end_matches(','), t)?]);
    }
    if lead(s, &["replace what is in", "replace what's in", "replace whatever is in", "overwrite"]).is_some() {
        let (f, t) = first(" with ")?;
        return done(vec![set(lead(f, &["replace what is in", "replace what's in", "replace whatever is in", "overwrite"])?.1, t)?]);
    }
    if let Some((_, rest)) = lead(s, &["clear", "empty", "erase", "wipe", "blank"]) {
        let rest = lead(rest, &["out", "everything in", "the text in", "what is in", "what's in"]).map_or(rest, |(_, r)| r);
        return done(vec![format!("clear the text in \"{}\"", known(rest)?)]);
    }
    if let Some((_, rest)) = lead(s, &["name it", "call it", "title it"]) {
        let f = ["title", "file name", "name"].iter().find_map(|f| known(f))?;
        return done(vec![set(&f, rest)?]);
    }
    if lead(s, &["set", "change", "make"]).is_some() {
        let (f, t) = first(" to ").or_else(|| at(" as "))?;
        return done(vec![set(lead(f, &["set", "change", "make"])?.1, t)?]);
    }
    let (f, t) = s.split_once(':').or_else(|| s.split_once(" is ").filter(|_| lead(s, &["the"]).is_some()))?;
    done(vec![put(f, t)?])
}

/// "After clicking bold, click italic", "before you click italic, click bold".
fn turned(s: &str) -> Option<Said> {
    let (first, rest) = lead(s, &["after", "before", "once"])?;
    let (a, b) = rest.split_once(',')?;
    let a = lead(a, &["you have", "you've", "you", "that you", "having"]).map_or(a, |(_, r)| r);
    let a = sense::from_ing(a).or_else(|| starts_step(a).then(|| a.to_string()))?;
    let b = trimmed(b);
    if !starts_step(b) {
        return None;
    }
    Some(Said { steps: if first == "before" { vec![b.into(), a] } else { vec![a, b.into()] }, note: None })
}

/// What `s` means in plain forms, or `None` when it is best left as it is.
pub fn plain(s: &str, here: &Here) -> Option<Said> {
    let whole = key(s);
    if here.names.iter().any(|n| key(n) == whole) {
        return None;
    }
    understood(s, here)
}

fn understood(s: &str, here: &Here) -> Option<Said> {
    let turned_into_latin = latin(s);
    let s = turned_into_latin.as_deref().unwrap_or(s);
    if s.len() > 300 {
        return None;
    }
    let short = trimmed(s);
    // "Open open Paint".
    let short = short.split_once(' ').filter(|(a, r)| !a.is_empty() && lead(r, VERBS_TWICE).is_some_and(|(v, _)| v.eq_ignore_ascii_case(a))).map_or(short, |(_, r)| r);
    if let Some(all) = turned(short) {
        return Some(all);
    }
    // "The Projects folder inside Claude": several of that name are shown, never guessed.
    if let Some((_, rest)) = lead(short, &["open", "show me", "go to", "find"]) {
        let at = rest.to_ascii_lowercase();
        if let Some((i, _)) = [" folder inside ", " folder in "].iter().find_map(|w| at.find(w).map(|i| (i, w))).filter(|(i, _)| words(&rest[..*i]).len() <= 4) {
            let name = without_article(&rest[..i]);
            if web::folder_name(name).is_none() && crate::know::drive(rest).is_none() && !name.is_empty() {
                return Some(Said { steps: vec![format!("find the folder {name}"), "open it".into()], note: None });
            }
        }
    }
    if let Some(all) = path(short) {
        return Some(all);
    }
    if let Some(all) = several(short, here).or_else(|| filling(short, here)) {
        return Some(all);
    }
    let all = cut(short);
    let browser = here.browser;
    let good = |kind: &str, said: &str| means(kind, said, here);
    for (left, right) in BROWSER.iter().filter(|_| browser).chain(TABLE) {
        let pattern: Vec<&str> = left.split(' ').collect();
        let Some(f) = fit(short, &all, &pattern, &good) else { continue };
        let Some(out) = say(right, &f, here) else { continue };
        // Already in a form that is known: nothing to change.
        return (out.steps.len() > 1 || out.note.is_some() || key(&out.steps[0]) != key(s)).then_some(out);
    }
    // Only the small words around it were in the way.
    (short.len() < s.trim_end_matches(['.', '!', '?', ' ']).len() && starts_step(short)).then(|| Said { steps: vec![short.into()], note: None })
}
const VERBS_TWICE: &[&str] = &["open", "click", "press", "start", "launch", "close", "type", "scroll", "go"];

/// The command among other words: "I've got a meeting, get Zoom ready", "printer settings, open them up".
pub fn among(s: &str, here: &Here) -> Option<Said> {
    if !quoted(s).is_empty() || s.len() > 300 || lead(trimmed(s), &["type", "write", "enter", "dictate", "search", "google", "look up"]).is_some() {
        return None;
    }
    let raw = || s.split([',', ';', '.', '!', '?', '\n']);
    if raw().skip(1).any(|p| sense::change(p.trim(), true).is_some()) {
        return None;
    }
    let parts: Vec<&str> = raw().map(trimmed).filter(|p| !p.is_empty() && !["thanks", "thank you", "please", "cheers"].contains(&key(p).as_str())).collect();
    // A dot may be part of a name.
    if !(2..=4).contains(&parts.len()) || s.split_whitespace().any(|w| w.trim_end_matches(['.', ',', '!']).contains('.')) {
        return None;
    }
    // One of these, and the rest of the sentence is not just talk.
    const TURNS: &[&str] = &["mean", "meant", "better", "correction", "instead", "actually", "wait", "rather", "er", "sorry", "after", "before", "then", "undo", "else", "except", "unless", "until", "if"];
    if words(s).iter().any(|w| TURNS.contains(&w.as_str())) {
        return None;
    }
    let no = parts.iter().any(|p| sense::forbids(p) || lead(p, &["whatever you do"]).is_some());
    // "80, actually make that 35" is settled by the rules for changing one's mind, and so is "don't do this, do that".
    if no && parts.iter().any(|p| !sense::forbids(p) && starts_step(p)) {
        return None;
    }
    let last = parts[parts.len() - 1];
    const OPEN_IT: &[&str] = &["open it up", "open them up", "open it", "open them", "open that", "open", "open up", "show it", "show me", "bring it up", "pull it up", "open its page", "open that page", "open its settings", "take me there", "take me to that setting", "take me to those settings", "go there", "khol do", "kholo", "please"];
    if OPEN_IT.contains(&key(last).as_str()) && !no {
        let topic = without_article(parts[parts.len() - 2]);
        if let Some(o) = means("o", topic, here) {
            return Some(Said { steps: vec![format!("open {o}")], note: None });
        }
        if let Some(p) = page_in(topic).filter(|p| covered(&words(topic), p, &["settings", "setting", "set", "setup", "page", "options", "change", "connect", "different", "another", "where"])) {
            return Some(Said { steps: vec![format!("open {p} settings")], note: None });
        }
        if crate::know::paper(topic) && words(topic).len() <= 6 && key(last) != "please" {
            return Some(Said { steps: vec![format!("find the file {topic}"), "open it".into()], note: None });
        }
    }
    use crate::steps::Kind;
    let does = |p: &&str| -> Option<Said> {
        understood(p, here).or_else(|| {
            let kind = crate::steps::parse(p).kind;
            let sure = matches!(kind, Kind::System | Kind::Keys) || starts_step(p) && matches!(kind, Kind::Scroll | Kind::Frame | Kind::Web | Kind::Switch);
            sure.then(|| Said { steps: vec![p.to_string()], note: None })
        })
    };
    let all: Vec<Option<Said>> = parts.iter().map(does).collect();
    let mut done: Vec<&Said> = all.iter().flatten().collect();
    if no {
        return done.is_empty().then(|| Said { steps: vec![], note: Some("Nothing was done, because you said not to.".into()) });
    }
    // Two commands, or one that is not understood, are not for guessing.
    const DOES: &[&str] = &["open", "close", "start", "launch", "click", "press", "type", "write", "play", "stop", "delete", "send", "save", "copy", "paste", "search", "find", "switch", "mute", "lock", "scroll", "select", "cancel", "take", "run", "show", "hide", "leave", "keep", "not", "no", "never"];
    let other = parts.iter().zip(&all).any(|(p, d)| d.is_none() && (starts_step(p) || words(p).iter().any(|w| DOES.contains(&w.as_str()))));
    if done.len() == 1 && !other { done.pop().map(|d| Said { steps: d.steps.clone(), note: d.note.clone() }) } else { None }
}

/// The settings page a sentence is about, when it names just one.
fn page_in(s: &str) -> Option<&'static str> {
    let said = words(s);
    let mut all: Vec<&'static str> = (1..=2).flat_map(|n| said.windows(n).filter_map(|w| web::page_name(&w.join(" "))).collect::<Vec<_>>()).filter(|p| !["about", "apps", "date"].contains(p)).collect();
    all.dedup();
    if all.len() == 1 { all.pop() } else { None }
}

/// Words that change nothing about what is wanted.
const FILL: &[&str] = &[
    "the", "a", "an", "my", "this", "that", "it", "its", "to", "for", "me", "i", "you", "us", "please", "now", "just", "can", "could", "would", "will", "be", "is", "are", "so", "in", "on", "of", "at", "with", "up", "there", "here", "bit", "little", "really", "quickly", "get", "have", "make", "let", "go", "want", "need", "like",
    "app", "program", "window", "way", "any", "thing", "one", "again", "already", "going", "s", "d", "m", "ve", "ll", "re", "some", "all", "am", "do", "too", "right", "hey", "ok", "okay",
];

/// Is every word accounted for? A word that nobody understood may be the one that matters: "undo the maximise".
fn covered(said: &[String], name: &str, keys: &[&str]) -> bool {
    let name = words(name);
    said.iter().all(|w| FILL.contains(&w.as_str()) || keys.contains(&w.as_str()) || name.contains(w))
}

/// The last thing to try without a model: a word for what to do and one thing it can be about, in any order.
/// Only for what does no harm; closing something still asks first.
pub fn guess(s: &str, here: &Here) -> Option<Said> {
    let short = trimmed(s);
    let said = words(short);
    let has = |l: &[&str]| said.iter().any(|w| l.contains(&w.as_str()));
    if said.len() < 2 || said.len() > 16 || !quoted(s).is_empty() || has(&["don", "dont", "not", "no", "never", "without", "avoid", "rather", "instead", "nothing", "needn", "leave", "cancel", "type", "write", "google", "youtube", "tell", "why", "who", "when", "should", "email", "message"]) || lead(short, &["how do", "how to", "how can", "find", "search", "look up", "look for", "is", "are", "did"]).is_some() {
        return None;
    }
    let one = |step: String| Some(Said { steps: vec![step], note: None });
    // More than one thing is wanted: half of it would be the wrong answer.
    if has(&["then", "or", "also", "but"]) || has(&["and"]) && !has(&["folder"]) {
        return None;
    }
    // Things that are named, the longest first.
    let runs = || (1..=4usize).rev().flat_map(|n| said.windows(n.min(said.len())).map(|w| w.join(" ")).collect::<Vec<_>>());
    let clear = |n: &String| n.chars().count() > 2 && !["window", "screen", "the", "and", "for", "now", "back", "sound", "music", "song", "settings", "open", "app", "program", "file", "folder", "full", "size", "front", "this", "that", "its"].contains(&n.as_str());
    // For each thing that can be done: the words for it, one of which must be there, and words that may stand beside them.
    let does = |keys: &[&str], beside: &[&str], name: &str| has(keys) && covered(&said, name, &[keys, beside].concat());
    const SHRINK: &[&str] = &["hide", "minimize", "minimise", "minimized", "minimised", "tuck"];
    const GROW: &[&str] = &["maximize", "maximise", "maximized", "maximised", "bigger", "larger", "enlarge", "full", "fill"];
    const SHUT: &[&str] = &["shut", "close", "quit", "closed", "dismiss", "gone"];
    const FRONT: &[&str] = &["front", "switch", "jump", "focus", "bring", "hop", "flip", "back"];
    const LOOKS: &[&str] = &["window", "tab", "spreadsheet", "sheet", "document", "size", "screen", "whole", "away", "down", "taskbar", "into", "as", "over", "across", "altogether", "completely", "take", "put", "i'm", "done", "forward"];
    if !has(&["volume", "sound", "audio", "noise"]) {
        // One word of a title is little: "budget" counts, with "window" or "spreadsheet" beside it.
        let kind = has(&["window", "tab", "spreadsheet", "sheet", "document", "front"]);
        let window = runs().filter(clear).find_map(|n| open_window(&n, here).filter(|_| kind || here.windows.iter().any(|w| key(&w.1) == n)).map(|t| (n, t)));
        let this = has(&["this", "it"]) && window.is_none();
        let target = window.clone().or_else(|| this.then(|| (String::new(), "this window".to_string())));
        // A tab is part of a window, never the whole of it.
        if let Some((n, t)) = target.filter(|_| !has(&["tab", "tabs"])) {
            for (keys, verb) in [(SHRINK, "minimize"), (GROW, "maximize"), (SHUT, "close")] {
                if does(keys, LOOKS, &n) && (verb != "maximize" || !has(&["full", "fill"]) || has(&["screen", "size"])) {
                    return one(format!("{verb} {t}"));
                }
            }
            if window.is_some() && (does(FRONT, LOOKS, &n) || covered(&said, &n, &[]) && has(&["window", "go", "get"])) {
                return one(format!("switch to {t}"));
            }
        }
        if has(&["desktop"]) && has(&["everything", "windows", "all"]) && covered(&said, "desktop", &["everything", "windows", "clear", "off", "away", "hide", "see", "show", "from"]) {
            return one("show the desktop".into());
        }
    }
    const RUN: &[&str] = &["open", "start", "started", "launch", "launched", "run", "running", "ready", "bring", "pull", "fire", "boot", "load", "kholo", "khol", "chalu", "chalao", "opened", "use"];
    if let Some((n, a)) = runs().filter(clear).find_map(|n| program(&n, &here.apps).map(|a| (n, a))) {
        if does(RUN, &["client", "software", "application", "karo", "karna", "hai", "do", "zara", "thing", "microsoft", "google"], &n) {
            return one(format!("open {a}"));
        }
    }
    const TRACK: &[&str] = &["song", "track", "tune", "music", "playing", "play", "what", "s"];
    if has(&["song", "track", "tune", "music"]) {
        for (keys, step) in [(&["next", "skip", "following"][..], "next song"), (&["previous", "before", "last"], "previous song"), (&["pause", "stop", "hold"], "pause the music")] {
            if does(keys, TRACK, "") || does(keys, &[TRACK, &["back", "ahead", "jump", "moment", "minute", "second", "over"]].concat(), "") {
                return one(step.into());
            }
        }
    }
    if has(&["volume", "sound", "audio", "noise", "loud", "louder", "quieter", "mute", "unmute", "silent", "speakers", "loudness"]) {
        const ABOUT: &[&str] = &["volume", "sound", "audio", "noise", "speakers", "loudness", "computer", "laptop", "turn", "put", "set", "bring", "drop", "crank", "computer's", "should", "completely", "everything"];
        let number = said.iter().filter_map(|w| number(w).filter(|n| *n > 1 && *n <= 100)).collect::<Vec<_>>();
        let digits = said.iter().find(|w| number.len() == 1 && crate::steps::number(w) == number.first().copied()).cloned().unwrap_or_default();
        let is = |keys: &[&str]| does(keys, ABOUT, &digits);
        if number.len() > 1 {
            return None;
        }
        if let Some(n) = number.first() {
            return if !has(&["down", "up", "by"]) || has(&["to", "at"]) { covered(&said, &digits, &[ABOUT, &["percent", "down", "up"]].concat()).then(|| Said { steps: vec![format!("set the volume to {n}")], note: None }) } else { None };
        }
        for (keys, step) in [
            (&["unmute"][..], "unmute the sound"), (&["mute", "silence", "off", "silent", "kill", "hush"], "mute the sound"), (&["max", "maximum", "full"], "set the volume to 100"), (&["half", "halfway"], "set the volume to 50"),
            (&["down", "lower", "quieter", "softer", "less", "reduce", "loud"], "volume down"), (&["louder", "higher", "more", "raise", "increase"], "volume up"),
        ] {
            if is(keys) {
                return one(step.into());
            }
        }
        return None;
    }
    if let Some(p) = page_in(short).filter(|p| has(&["settings", "setting", "options"]) && covered(&said, p, &["settings", "setting", "page", "options", "change", "connect", "configure", "setup", "set", "adjust", "open", "take", "show", "different", "where", "windows"])) {
        return one(format!("open {p} settings"));
    }
    // What is in a folder, however it is asked.
    if has(&["what", "what's", "whats", "list", "name", "many", "which", "does", "do", "anything", "stuff", "contents", "inside", "everything", "files", "kya"]) && !has(&["open"]) {
        const EDGE: &[&str] = &["the", "my", "in", "inside", "of", "a", "have", "has", "for", "are", "is", "does", "do", "any", "called", "named", "right", "now", "me", "from", "on", "there", "contain", "hold", "s", "that", "this", "with", "and", "to", "at", "into", "it"];
        let edge = |w: &String| EDGE.contains(&w.as_str());
        let run = |from: usize| said[from..].iter().take_while(|w| !edge(w) && *w != "folder").take(4).cloned().collect::<Vec<_>>().join(" ");
        let place = web::FOLDER_WORDS.iter().find(|w| said.iter().any(|s| s == *w)).map(|w| w.to_string());
        let named = said.iter().position(|w| w == "folder").and_then(|at| {
            let before: Vec<String> = said[..at].iter().rev().take_while(|w| !edge(w)).take(4).cloned().collect();
            let before = before.into_iter().rev().collect::<Vec<_>>().join(" ");
            let after = said[at + 1..].iter().position(|w| !["called", "named", "name"].contains(&w.as_str())).map_or(String::new(), |i| run(at + 1 + i));
            [before, after].into_iter().find(|n| !n.is_empty())
        });
        let inside = said.iter().position(|w| w == "inside").map(|at| run(at + 1)).filter(|n| !n.is_empty());
        // "What's in D drive Movies"
        let on = crate::know::drive(short).map(|d| words(&d.0).into_iter().filter(|w| !edge(w) && !["what", "whats", "list", "name", "which", "anything", "stuff", "contents", "everything", "files", "tell", "show", "keep", "did", "i", "has", "many", "how"].contains(&w.as_str())).take(4).collect::<Vec<_>>().join(" ")).filter(|n| !n.is_empty() && !has(&["space", "room", "free", "full", "big", "size"]));
        let folder = named.or(on).or(place.filter(|_| has(&["in", "inside", "files", "folder"]))).or(inside).filter(|n| !["it", "this", "that"].contains(&n.as_str()))?;
        let disk = crate::know::drive(short).map_or(String::new(), |d| format!(" on {} drive", d.1.trim_end_matches(':')));
        let ask = if has(&["many"]) { "how many files are in it" } else { "what is in it" };
        return Some(Said { steps: vec![format!("find the folder {folder}{disk}"), ask.into()], note: None });
    }
    None
}

/// "D:\Movies", said or typed as it is: a folder or a file, and what to do with it.
fn path(s: &str) -> Option<Said> {
    let at = s.find(":\\").filter(|i| *i > 0 && s.as_bytes()[*i - 1].is_ascii_alphabetic())?;
    let whole = s[at - 1..].trim_end_matches(['?', '.', '!', ' ']);
    let (before, name) = (key(&s[..at - 1]), whole.rsplit('\\').next()?.trim());
    if name.is_empty() || words(name).len() > 5 {
        return None;
    }
    let disk = s[at - 1..at].to_lowercase();
    let file = dotted(name);
    let find = format!("find the {} {name} on {disk} drive", if file { "file" } else { "folder" });
    let does = words(&before);
    let has = |l: &[&str]| does.iter().any(|w| l.contains(&w.as_str()));
    let then = if has(&["what", "whats", "list", "many", "contents", "summarize", "describe"]) { "what is in it" } else if has(&["open", "show", "go", "take"]) || does.is_empty() { "open it" } else { return None };
    Some(Said { steps: vec![find, then.into()], note: None })
}

/// A slip of the finger or the ear, once nothing else was understood: "clik bold", "open crome", "volum up".
/// Only what then names something that is really there.
pub fn slip(s: &str, here: &Here) -> Option<String> {
    const VERBS: &[&str] = &["open", "click", "close", "scroll", "search", "minimize", "minimise", "maximize", "maximise", "select", "volume", "mute", "unmute", "press", "launch", "start", "switch", "refresh", "pause", "google", "take", "type"];
    const WHOLE: &[&str] = &[
        "select all", "volume up", "volume down", "mute the sound", "unmute the sound", "scroll down", "scroll up", "go back", "go forward", "new tab", "close the tab", "refresh the page", "take a screenshot", "lock the computer", "minimize this window",
        "minimise this window", "maximize this window", "maximise this window", "minimize the window", "minimise the window", "maximize the window", "maximise the window", "close the window", "show the desktop", "pause the music", "next song", "previous song", "undo that",
    ];
    let s = trimmed(s);
    let close = |a: &str, b: &str| ratio(a, b);
    let said = key(s);
    if let Some(w) = WHOLE.iter().find(|w| said.len() >= 7 && close(&said, w) >= 0.9 && !w.eq_ignore_ascii_case(&said)) {
        return Some(w.to_string());
    }
    let (first, rest) = s.split_once(' ')?;
    let low = bare(first);
    let verb = if starts_step(s) {
        low.clone()
    } else {
        let near = |v: &&&str| low.len() >= 3 && v.starts_with(&low[..low.chars().next().map_or(0, char::len_utf8)]) && close(&low, v) >= 0.75;
        VERBS.iter().filter(near).max_by(|a, b| close(&low, a).total_cmp(&close(&low, b)))?.to_string()
    };
    let rest = without_article(rest.trim());
    let joined = |t: &str| key(t).replace(' ', "");
    let want = joined(rest);
    let shorts = |a: &String| lead(a, MAKERS).filter(|(_, r)| !r.is_empty()).map_or(a.as_str(), |(_, r)| r).to_string();
    let nearest = |names: Vec<(String, String)>| {
        let mut all: Vec<(f32, String)> = names.into_iter().map(|(short, full)| (close(&want, &joined(&short)), full)).filter(|n| n.0 >= 0.8).collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Two that fit equally well: no guess.
        let tie = all.get(1).is_some_and(|b| b.0 > all[0].0 - 0.05 && b.1 != all[0].1);
        all.into_iter().next().filter(|_| !tie).map(|n| n.1)
    };
    let name = match verb.as_str() {
        "open" | "launch" | "start" => program(rest, &here.apps).or_else(|| (want.len() >= 4).then(|| nearest(here.apps.iter().map(|a| (shorts(a), a.clone())).chain(web::site_names().map(|n| (n.to_string(), n.to_string()))).collect())).flatten())?,
        "click" | "press" | "select" => format!("\"{}\"", control(rest, here).or_else(|| (want.len() >= 4).then(|| nearest(here.names.iter().map(|n| (n.clone(), n.replace('"', " "))).collect())).flatten())?),
        "close" => open_window(rest, here)?,
        _ => {
            let whole = format!("{verb} {rest}");
            return (verb != low && !["take", "type"].contains(&verb.as_str()) && matches!(crate::steps::parse(&whole).kind, crate::steps::Kind::System | crate::steps::Kind::Scroll | crate::steps::Kind::Frame | crate::steps::Kind::Web)).then_some(whole);
        }
    };
    let out = format!("{verb} {name}");
    (!out.eq_ignore_ascii_case(s)).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here() -> Here {
        let own = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Here {
            apps: own(&["Notepad", "Paint", "Calculator", "Google Chrome", "Word", "Excel", "Visual Studio Code", "Get Help", "Zoom Workplace", "Spotify", "Camera"]),
            windows: vec![("Doc".into(), "notepad".into()), ("Budget 2026 - Excel".into(), "excel".into()), ("Inbox - Gmail".into(), "chrome".into())],
            names: own(&["Bold", "Italic", "Underline", "Name", "Title", "Send", "Delete"]),
            fields: own(&["Name", "Title"]),
            browser: false,
            looked: true,
        }
    }

    fn means_to(said: &str) -> String {
        plain(said, &here()).map_or(String::new(), |s| s.steps.join(" | "))
    }

    #[test]
    fn a_command_among_other_words() {
        let mut h = here();
        h.apps.push("Task Manager".into());
        let of = |s: Option<Said>| s.map_or(String::new(), |s| s.steps.join(" | "));
        for (said, want) in [("I've got a meeting, get zoom running", "open Zoom Workplace"), ("something's frozen, bring up task manager", "open Task Manager"), ("printer settings, open them up", "open printer settings"), ("Spotify. open. thanks", "open Spotify"), ("I want to set up night light, open its page", "open night light settings"), ("lower the sound a bit, the baby's sleeping", "lower the sound a bit"), ("whatever you do, do not send that yet", ""), ("type hello, open paint", ""), ("click bold, scroll down", ""), ("don't click bold, click italic", ""), ("set the volume to 30, no, 50", ""), ("open youtube, actually gmail", ""), ("start calculator, after that start paint", ""), ("copy this, er, cut it I mean", ""), ("slides to make, so excel it is, open it", "")] {
            assert_eq!(of(among(said, &h)), want, "{said}");
        }
        for (said, want) in [("is there any way you could get the zoom workplace thing started", "open Zoom Workplace"), ("could the sound be a bit lower", "volume down"), ("go back to the song before", "previous song"), ("how many photos are in the goa trip folder", "find the folder goa trip | how many files are in it"), ("list out the stuff inside Claude for me", "find the folder claude | what is in it"), ("do I have anything in downloads", "find the folder downloads | what is in it"),
            ("don't open spotify", ""), ("why is spotify so slow to start", ""), ("write to spotify that I need help", ""), ("the word is out", ""), ("what a lovely day", ""), ("there's no need to open spotify", ""), ("undo the maximise on this window", ""), ("I want that doc window gone altogether", "close Doc"), ("spotify is so loud and I hate it", ""), ("the word app crashed when I tried to open it", ""), ("get zoom ready and then spotify", ""), ("organise a birthday party for grandma", "")] {
            assert_eq!(of(guess(said, &h)), want, "{said}");
        }
        assert_eq!(means_to("pop open D:\\Movies"), "find the folder Movies on d drive | open it");
    }

    #[test]
    fn everyday_ways() {
        for (said, want) in [
            ("run paint", "open Paint"), ("I need the calculator", "open Calculator"), ("get vs code running", "open Visual Studio Code"), ("fire up zoom", "open Zoom Workplace"), ("excel", "open Excel"), ("hey, open chrome real quick", "open Google Chrome"),
            ("copy", "press ctrl+c"), ("paste it here please", "press ctrl+v"), ("save my work", "press ctrl+s"), ("press the down arrow", "press down"), ("mute", "mute the sound"), ("it's too loud", "volume down"), ("make the volume 30", "set the volume to 30"),
            ("what is in the folder claude", "find the folder claude | what is in it"), ("what's inside the goa trip folder?", "find the folder goa trip | what is in it"), ("give me a summary of the folder taxes", "find the folder taxes | summarize what is in it"),
            ("find and open the folder movies", "find the folder movies | open it"), ("open the claude folder", "find the folder claude | open it"), ("open up kesariya.mp3", "find the file kesariya.mp3 | open it"),
            ("make it bold", "click \"Bold\""), ("bold, italic and underline please", "click \"Bold\" | click \"Italic\" | click \"Underline\""), ("send it", "click \"Send\""), ("open word and excel", "open Word | open Excel"), ("load spotify and also word", "open Spotify | open Word"), ("for the title, type Trip", "type \"Trip\" in \"Title\""), ("hit the delete button", "click \"Delete\""), ("a fresh notepad, if you would", "open Notepad"),
            ("set the title to Holiday", "replace the text in \"Title\" with \"Holiday\""), ("type Asha in name and Report in title", "type \"Asha\" in \"Name\" | type \"Report\" in \"Title\""), ("write this down: buy milk", "type \"buy milk\""),
            ("go to the excel window", "switch to excel"), ("what time is it", ""), ("what's the time", "what time is it"), ("after clicking bold, click italic", "click bold | click italic"),
            ("notepad kholo", "open Notepad"), ("volume thoda kam karo", "volume down"), ("claude folder mein kya hai", "find the folder claude | what is in it"), ("नोटपैड खोलो", "open Notepad"), ("आवाज़ बढ़ाओ", "volume up"), ("bold dabao", "click \"Bold\""),
        ] {
            assert_eq!(means_to(said), want, "{said}");
        }
    }

    #[test]
    fn left_alone() {
        for said in [
            "what time is it in tokyo", "I need help", "type run paint and copy it in title", "google how to mute a tab", "write run word", "don't mute it", "run the tests", "copy the invoice to taxes", "save the whales", "play despacito on youtube", "what is in the news", "click bold", "Bold", "make it stop",
            "click OK", "click buy now", "open the file menu", "set the volume to 80, actually make that 35", "there's no need to open spotify", "find the folder claude and tell me what is in it", "search for mute buttons", "send ravi the report", "what does the bold button do",
        ] {
            assert_eq!(means_to(said), "", "{said}");
        }
        // A control of that name comes first.
        let mut h = here();
        h.names.push("Mute".into());
        assert_eq!(plain("mute", &h), None);
        assert_eq!(plain("please mute it", &h).unwrap().steps, ["click \"Mute\""]);
        h.names.push("Save".into());
        assert_eq!(plain("save it", &h).unwrap().steps, ["click \"Save\""]);
    }

    /// What comes out is a form that needs no second round.
    #[test]
    fn once_is_enough() {
        for (_, right) in TABLE.iter().chain(BROWSER) {
            for part in right.split(") ").last().unwrap().split("; ").filter(|p| !p.contains(['@', '=', '['])) {
                let again = means_to(part);
                assert!(again.is_empty() || again.eq_ignore_ascii_case(part), "{part} -> {again}");
            }
        }
    }

    #[test]
    fn slips() {
        let h = here();
        for (said, want) in [("opn paint", Some("open Paint")), ("open crome", Some("open Google Chrome")), ("clik bold", Some("click \"Bold\"")), ("open yotube", Some("open YouTube")), ("open git hub", Some("open GitHub")), ("volum up", Some("volume up")), ("select al", Some("select all")), ("lunch paint", Some("launch Paint")), ("opan the camra", Some("open Camera")), ("open the door", None), ("close the deal", None), ("elect him", None), ("open sesame", None)] {
            assert_eq!(slip(said, &h).as_deref(), want, "{said}");
        }
    }

    #[test]
    fn writing_that_needs_a_model() {
        for (said, want) in [("write an email to my boss saying I'm sick", true), ("write a haiku about rain", true), ("write a python script that sorts files", true), ("write good morning", false), ("write \"a letter\"", false), ("write a", false), ("type an email address", false)] {
            assert_eq!(compose(said), want, "{said}");
        }
    }

    #[test]
    fn nothing_makes_it_panic() {
        for s in ["", " ", "?", "@", "in", "é", "और", "set to", "a, b", ": x", "x:", " and ", "open and", "type and in", "the", "fill with", "in type ", "नया", "after , ", "@a @a"] {
            let _ = (plain(s, &here()), slip(s, &here()), compose(s));
        }
    }
}
