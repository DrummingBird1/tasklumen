use super::Texts;

pub(super) const TEXTS: Texts = Texts {
    language: 0x0d,
    from_right: true,
    title: "התקנת Tasklumen",

    install: "התקנת Tasklumen {version}",
    update: "עדכון Tasklumen {installed} לגרסה {version}",
    mend: "בדיקה ותיקון של Tasklumen {version}",
    about_install: "Tasklumen מראה מה מאט את המחשב הזה. אם פועל עותק שהותקן רק בשבילכם, ההתקנה \
                    תסגור אותו.",
    about_service: "בהתקנה לכולם, Tasklumen נכנס לתיקיית התוכנות ונוסף לו שירות. השירות פועל רק \
                    כש־Tasklumen זקוק לו, וקורא מה ש־Windows לא מראה לאף אחד אחר.",
    about_replacement: "מנהל המשימות של Windows נשאר כמו שהוא. בגרסה מאוחרת יותר של Tasklumen \
                        אפשר יהיה לבחור מי מהשניים ייפתח ב־Ctrl+Shift+Esc.",
    about_update: "ההתקנה סוגרת את Tasklumen בזמן החלפת הקבצים. אם הגרסה החדשה לא תעבוד במחשב \
                   הזה, הגרסה הקודמת תחזור.",
    about_mend: "ההתקנה משווה כל קובץ של הגרסה הזאת לעותק שבתוכה, ומחליפה קבצים פגומים או \
                 חסרים.",
    privacy: "מדיניות הפרטיות",
    for_all: "התקנה לכל המשתמשים במחשב הזה",
    for_me: "התקנה רק בשבילי",
    for_me_note: "לא צריך מנהל מערכת. העותק הזה רואה פחות מ־Windows ומהמשתמשים האחרים.",
    start_update: "עדכון",
    start_mend: "בדיקה ותיקון",
    administrator: "Windows יבקש אישור של מנהל מערכת.",
    update_check: "לבדוק פעם ביום אם יש גרסה חדשה",

    installing: "Tasklumen בהתקנה",
    updating: "Tasklumen בעדכון",
    mending: "Tasklumen בבדיקה",
    removing: "Tasklumen בהסרה",
    replacing: "הגדרה של Windows משתנה",
    copying: "העתקת הקבצים",
    service: "הגדרת השירות",
    launcher: "החלפת התוכנה שפותחת את Tasklumen",
    closing: "סגירת Tasklumen",
    starting: "הפעלת Tasklumen",
    finishing: "סיום",
    going_back: "זה לא הצליח. הכול חוזר למצב הקודם.",
    taking_away: "הסרת הקבצים",
    stay_on: "ההתקנה משנה עכשיו את הקבצים של Tasklumen. היא צריכה רק רגע.",

    held_open: "תוכנה אחרת משתמשת בקובץ של Tasklumen",
    held_open_by: "הקובץ {file} פתוח בתוכנה {programs}. סגרו אותה ונסו שוב.",
    held_open_by_unknown: "הקובץ {file} פתוח בתוכנה כלשהי, ו־Windows לא יודע באיזו. סגרו תוכנות \
                           אחרות ונסו שוב.",
    try_again: "לנסות שוב",
    stop: "להפסיק ולבטל הכול",
    other_copy: "עותק אחר של Tasklumen פועל",
    other_copy_text: "הוא לא שייך להתקנה הזאת. סגרו אותו: לחצו בלחצן הימני של העכבר על הסמל שלו \
                      ליד השעון, ואז על \"יציאה\".",
    is_closed: "הוא כבר סגור",
    app_stays: "Tasklumen לא נסגר",
    app_stays_text: "אפשר להמתין עוד קצת, או לסיים אותו במנהל המשימות של Windows. אם ממשיכים \
                     בלעדיו, ההגדרות וההיסטוריה שלו נשארות במחשב הזה.",
    wait_longer: "להמתין עוד",
    open_task_manager: "לפתוח את מנהל המשימות של Windows",
    go_on: "להמשיך בלעדיו",
    older: "מותקנת גרסה חדשה יותר",
    older_text: "במחשב הזה נמצאת גרסה {installed}, וגרסה {version} ישנה יותר. ייתכן שהישנה לא \
                 תבין את כל ההגדרות.",
    install_older: "להתקין את הגרסה הישנה",

    installed: "Tasklumen {version} מותקן",
    in_start_menu: "הוא נמצא בתפריט התחלה.",
    close_other_first: "עותק אחר של Tasklumen עדיין פועל. סגרו אותו לפני שתפתחו את זה מתפריט \
                        התחלה.",
    in_order: "Tasklumen {version} תקין",
    in_order_text: "כל הקבצים נכונים, והשירות עונה.",
    removed: "Tasklumen הוסר",
    data_stays: "ההגדרות וההיסטוריה שלו עדיין נמצאות בתיקייה הזאת, ואפשר למחוק אותן: {folder}",
    later: "קבצים שעדיין בשימוש יימחקו כש־Windows יופעל בפעם הבאה.",
    previous_is_gone: "Windows פותח שוב את מנהל המשימות שלו. הכלי שנפתח לפני Tasklumen כבר לא \
                       קיים: {tool}",
    other_tool_stays: "בינתיים כלי אחר נפתח במקום מנהל המשימות של Windows, וההתקנה השאירה אותו \
                       כמו שהוא: {tool}",
    for_all_already: "Tasklumen מותקן לכל המשתמשים במחשב הזה",
    for_all_already_text: "עותק שני רק בשבילכם לא היה נפתח אף פעם. השתמשו בזה שבתפריט התחלה.",

    not_installed: "לא ניתן היה להתקין את Tasklumen",
    not_updated: "לא ניתן היה לעדכן את Tasklumen",
    not_mended: "לא ניתן היה לתקן את Tasklumen",
    not_removed: "לא ניתן היה להסיר את Tasklumen",
    not_replaced: "Tasklumen לא יכול להיפתח במקום מנהל המשימות של Windows",
    not_given_back: "לא ניתן היה להחזיר את מנהל המשימות של Windows",
    nothing_changed: "שום דבר לא השתנה.",
    unfinished: "עוד לא הכול תקין. הפעילו שוב את תוכנית ההתקנה, או פתחו את ההגדרות של Windows, \
                 עברו אל האפליקציות ובחרו \"שנה\" ליד Tasklumen.",
    by_hand: "אם Ctrl+Shift+Esc לא פותח דבר, פתחו מסוף כמנהל מערכת והריצו את הפקודה הזאת. אחריה \
              Windows יפתח שוב את מנהל המשימות שלו:",
    misuse: "תוכנית ההתקנה לא יודעת מה לעשות",
    misuse_text: "הפעילו אותה בלי מילים אחרי השם שלה.",
    show_details: "הצגת הפרטים",
    hide_details: "הסתרת הפרטים",

    busy: "תוכנית ההתקנה כבר פועלת. המתינו עד שהיא תסיים, ונסו שוב.",
    no_administrator: "לזה צריך הרשאות של מנהל מערכת, ו־Windows לא מבקש אותן במחשב הזה. היכנסו \
                       ל־Windows בחשבון של מנהל מערכת, והפעילו שם את תוכנית ההתקנה.",
    windows_says: "ההודעה של Windows: {message}",
    journal_of: "תוכנית ההתקנה של גרסה {version} התחילה כאן משהו ולא סיימה. הפעילו שוב את אותה \
                 גרסה של תוכנית ההתקנה, או גרסה חדשה יותר.",
    journal_of_unknown: "תוכנית התקנה חדשה יותר התחילה כאן משהו ולא סיימה. הורידו את הגרסה \
                         החדשה ביותר של תוכנית ההתקנה והפעילו אותה.",
    not_ours: "תוכנית ההתקנה לא יצרה את זה, ולכן לא נוגעת בזה: {path}",
    damaged: "קבצים של Tasklumen פגומים או חסרים. הורידו שוב את תוכנית ההתקנה והפעילו אותה.",
    blocked: "הקובץ {file} לא יכול לפעול במחשב הזה. ייתכן שתוכנת אבטחה או כלל של הארגון חוסמים \
              אותו.",
    service_is_silent: "השירות של Tasklumen לא עונה.",
    app_stayed: "לא ניתן היה לסגור את Tasklumen.",
    no_user: "אף אחד לא מחובר כאן, ולכן הגרסה החדשה לא יכולה להראות שהיא עובדת.",
    not_proven: "הגרסה החדשה לא עבדה במחשב הזה.",
    package: "העדכון פגום, או שהוא לא הגיע מהיוצרים של Tasklumen.",
    not_local: "העדכון צריך להיות בכונן של המחשב הזה.",
    too_old: "אסור עוד להתקין את הגרסה הזאת. הורידו את החדשה ביותר.",
    newer_is_there: "מותקנת הגרסה החדשה יותר {installed}.",
    step_failed: "אחד השלבים לא הצליח.",
    only_installed: "רק העותק שבתיקיית התוכנות יכול לעשות את זה.",
    only_without_administrator: "עותק רק בשבילכם מותקן בלי הרשאות של מנהל מערכת. הפעילו את \
                                 תוכנית ההתקנה כרגיל.",
    safe_mode: "Windows פועל במצב בטוח.",
    unusual_path: "בנתיב של תיקיית התוכנות יש אותיות שמשימה מתוזמנת של Windows לא יכולה \
                   להשתמש בהן.",
    path_filter: "כלי אחר שינה את הדרך שבה Windows מפעיל את מנהל המשימות שלו.",
    policy: "הארגון שלכם לא מאפשר לכם לפתוח מנהל משימות.",
    app_locker: "במחשב הזה יש כללים שקובעים אילו תוכנות מותר להפעיל. הם עלולים לחסום את \
                 Tasklumen בכל רגע, ואז שום מנהל משימות לא היה נפתח.",
    other_tool: "הכלי הזה נפתח במקום מנהל המשימות של Windows, ולא הסכמתם לוותר עליו: {tool}",
};
