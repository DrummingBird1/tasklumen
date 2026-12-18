//! The only thing that the launcher ever shows: that neither task manager could be opened, what
//! Windows says about it, and how everything can be put in order by hand.

use super::facts::somebody_is_there;
use tasklumen_ipc::names::PRODUCT;
use tasklumen_ipc::win::error::WinError;
use tasklumen_ipc::win::replacement::repair_line;
use tasklumen_ipc::win::wide::Wide;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_RIGHT, MB_RTLREADING, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW,
};

pub(super) fn show(error: WinError) {
    if !somebody_is_there() {
        return;
    }
    // SAFETY: the call has no conditions.
    let words = Words::of(unsafe { GetUserDefaultUILanguage() });
    let (Ok(text), Ok(title)) = (Wide::new(words.text(error)), Wide::new(PRODUCT)) else {
        return;
    };
    let mut style = MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST;
    if words.from_right {
        style |= MB_RTLREADING | MB_RIGHT;
    }
    // SAFETY: both texts end with a 0 and outlive the call.
    unsafe { MessageBoxW(None, text.pcwstr(), title.pcwstr(), style) };
}

struct Words {
    /// The languages of Windows that are meant, without the country.
    language: u16,
    from_right: bool,
    nothing_opened: &'static str,
    /// Before the text of Windows.
    windows_says: &'static str,
    /// Before the line that the user can type.
    repair: &'static str,
}

impl Words {
    fn of(language: u16) -> &'static Self {
        /// The upper bits are the country.
        const LANGUAGE: u16 = 0x3ff;
        ALL.iter()
            .find(|words| words.language == language & LANGUAGE)
            .unwrap_or(&ENGLISH)
    }

    fn text(&self, error: WinError) -> String {
        format!(
            "{}\n\n{}\n{}\n\n{}\n\n{}",
            self.nothing_opened,
            self.windows_says,
            error.message(),
            self.repair,
            repair_line()
        )
    }
}

const ENGLISH: Words = Words {
    language: 0x09,
    from_right: false,
    nothing_opened: "Neither Tasklumen nor Windows Task Manager could be opened.",
    windows_says: "Windows says:",
    repair: "If this happens again, open a terminal as administrator and run this command. \
             After that, Windows opens its own Task Manager again:",
};

static ALL: [Words; 9] = [
    ENGLISH,
    Words {
        language: 0x07,
        from_right: false,
        nothing_opened: "Weder Tasklumen noch der Task-Manager von Windows konnte geöffnet \
                         werden.",
        windows_says: "Windows meldet:",
        repair: "Wenn das wieder geschieht, öffnen Sie ein Terminal als Administrator und \
                 führen Sie diesen Befehl aus. Danach öffnet Windows wieder den eigenen \
                 Task-Manager:",
    },
    Words {
        language: 0x0d,
        from_right: true,
        nothing_opened: "לא ניתן היה לפתוח את Tasklumen, וגם לא את מנהל המשימות של Windows.",
        windows_says: "ההודעה של Windows:",
        repair: "אם זה קורה שוב, פתחו מסוף כמנהל מערכת והריצו את הפקודה הזאת. אחריה Windows \
                 יפתח שוב את מנהל המשימות שלו:",
    },
    Words {
        language: 0x0a,
        from_right: false,
        nothing_opened: "No se ha podido abrir ni Tasklumen ni el Administrador de tareas de \
                         Windows.",
        windows_says: "Mensaje de Windows:",
        repair: "Si vuelve a ocurrir, abra un terminal como administrador y ejecute este \
                 comando. Después, Windows volverá a abrir su propio Administrador de tareas:",
    },
    Words {
        language: 0x0c,
        from_right: false,
        nothing_opened: "Ni Tasklumen ni le Gestionnaire des tâches de Windows n’ont pu être \
                         ouverts.",
        windows_says: "Message de Windows :",
        repair: "Si cela se reproduit, ouvrez un terminal en tant qu’administrateur et exécutez \
                 cette commande. Windows ouvrira ensuite de nouveau son propre Gestionnaire des \
                 tâches :",
    },
    Words {
        language: 0x16,
        from_right: false,
        nothing_opened: "Não foi possível abrir o Tasklumen nem o Gerenciador de Tarefas do \
                         Windows.",
        windows_says: "Mensagem do Windows:",
        repair: "Se isso acontecer de novo, abra um terminal como administrador e execute este \
                 comando. Depois disso, o Windows volta a abrir o seu próprio Gerenciador de \
                 Tarefas:",
    },
    Words {
        language: 0x19,
        from_right: false,
        nothing_opened: "Не удалось открыть ни Tasklumen, ни диспетчер задач Windows.",
        windows_says: "Сообщение Windows:",
        repair: "Если это повторится, откройте терминал от имени администратора и выполните эту \
                 команду. После этого Windows снова будет открывать свой диспетчер задач:",
    },
    Words {
        language: 0x04,
        from_right: false,
        nothing_opened: "无法打开 Tasklumen，也无法打开 Windows 任务管理器。",
        windows_says: "Windows 的消息：",
        repair: "如果再次出现此问题，请以管理员身份打开终端并运行以下命令。之后 Windows \
                 会重新打开自带的任务管理器：",
    },
    Words {
        language: 0x11,
        from_right: false,
        nothing_opened: "Tasklumen も Windows のタスク マネージャーも開けませんでした。",
        windows_says: "Windows からのメッセージ:",
        repair: "この問題が再び起きる場合は、管理者としてターミナルを開き、次のコマンドを実行して\
                 ください。その後は、Windows が標準のタスク マネージャーを再び開きます:",
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::ERROR_ACCESS_DENIED;

    #[test]
    fn everybody_gets_the_error_and_the_way_out() {
        let error = WinError::new("open Windows Task Manager", ERROR_ACCESS_DENIED);
        for words in &ALL {
            let text = words.text(error);
            assert!(text.contains(&error.message()), "{text}");
            assert!(text.ends_with(&repair_line()), "{text}");
            assert!(text.contains(PRODUCT), "{text}");
            // A line that was broken in the source.
            assert!(!text.contains("  "), "{text}");
        }
    }

    #[test]
    fn the_language_counts_and_not_the_country() {
        let first = |language| Words::of(language).windows_says;
        assert_eq!(first(0x0409), "Windows says:");
        assert_eq!(first(0x0c07), "Windows meldet:");
        assert_eq!(first(0x040d), "ההודעה של Windows:");
        assert!(Words::of(0x040d).from_right);
        // Finnish.
        assert_eq!(first(0x040b), "Windows says:");
    }
}
