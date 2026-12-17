use super::Texts;

pub(super) const TEXTS: Texts = Texts {
    language: 0x09,
    from_right: false,
    title: "Tasklumen setup",

    install: "Install Tasklumen {version}",
    update: "Update Tasklumen {installed} to {version}",
    mend: "Check and repair Tasklumen {version}",
    about_install: "Tasklumen shows what is slowing this PC down. If a copy that only you have \
                    installed is running, setup closes it.",
    about_service: "For everybody, setup puts Tasklumen into the folder for programs and adds a \
                    service. It runs only while Tasklumen needs it, and reads what Windows shows \
                    to nobody else.",
    about_replacement: "Windows Task Manager stays as it is. In the settings of Tasklumen you can \
                        choose later which of the two opens with Ctrl+Shift+Esc.",
    about_update: "Setup closes Tasklumen while it exchanges the files. If the new version does \
                   not work on this PC, the old one comes back.",
    about_mend: "Setup compares every file of this version with its own copy, and replaces what \
                 is damaged or missing.",
    privacy: "Privacy policy",
    for_all: "Install for everybody on this PC",
    for_me: "Install only for me",
    for_me_note: "No administrator is needed. This copy sees less of Windows and of other users.",
    start_update: "Update",
    start_mend: "Check and repair",
    administrator: "Windows asks for an administrator.",
    update_check: "Check once a day for a new version",

    installing: "Tasklumen is being installed",
    updating: "Tasklumen is being updated",
    mending: "Tasklumen is being checked",
    removing: "Tasklumen is being removed",
    replacing: "A setting of Windows is being changed",
    copying: "Copying files",
    service: "Setting up the service",
    launcher: "Exchanging the program that opens Tasklumen",
    closing: "Closing Tasklumen",
    starting: "Starting Tasklumen",
    finishing: "Finishing",
    going_back: "That did not work. Everything goes back to what it was.",
    taking_away: "Removing files",
    stay_on: "Setup is changing the files of Tasklumen. It needs a moment.",

    held_open: "Another program is using a file of Tasklumen",
    held_open_by: "{programs} has {file} open. Close it and try again.",
    held_open_by_unknown: "A program has {file} open, and Windows does not know which one. Close \
                           other programs and try again.",
    try_again: "Try again",
    stop: "Stop and undo everything",
    other_copy: "Another copy of Tasklumen is running",
    other_copy_text: "It does not belong to this installation. Close it: click its icon beside \
                      the clock with the right mouse button, and then \"Quit\".",
    is_closed: "It is closed now",
    app_stays: "Tasklumen does not close",
    app_stays_text: "Wait a little longer, or end it in Windows Task Manager. If you go on \
                     without it, its settings and its history stay on this PC.",
    wait_longer: "Wait longer",
    open_task_manager: "Open Windows Task Manager",
    go_on: "Go on without it",
    older: "A newer version is installed",
    older_text: "Version {installed} is on this PC, and {version} is older. The older one may not \
                 understand all settings.",
    install_older: "Install the older version",

    installed: "Tasklumen {version} is installed",
    in_start_menu: "You find it in the Start menu.",
    close_other_first: "Another copy of Tasklumen is still running. Close it before you open this \
                        one from the Start menu.",
    in_order: "Tasklumen {version} is in order",
    in_order_text: "All files are right, and the service answers.",
    removed: "Tasklumen is removed",
    data_stays: "Its settings and its history are still in this folder, and you can delete them: \
                 {folder}",
    later: "Files that are still in use go when Windows starts the next time.",
    previous_is_gone: "Windows opens its own Task Manager again. The tool that opened before \
                       Tasklumen does not exist any more: {tool}",
    other_tool_stays: "Another tool opens instead of Windows Task Manager by now, and setup has \
                       left it as it is: {tool}",
    for_all_already: "Tasklumen is installed for everybody on this PC",
    for_all_already_text: "A second copy only for you would never open. Use the one in the Start \
                           menu.",

    not_installed: "Tasklumen could not be installed",
    not_updated: "Tasklumen could not be updated",
    not_mended: "Tasklumen could not be repaired",
    not_removed: "Tasklumen could not be removed",
    not_replaced: "Tasklumen cannot open instead of Windows Task Manager",
    not_given_back: "Windows Task Manager could not be brought back",
    nothing_changed: "Nothing was changed.",
    unfinished: "Not everything is in order yet. Start setup again, or open the settings of \
                 Windows, go to the apps, and choose \"Modify\" for Tasklumen.",
    by_hand: "If Ctrl+Shift+Esc opens nothing, open a terminal as administrator and run this \
              command. After that, Windows opens its own Task Manager again:",
    misuse: "Setup does not know what to do",
    misuse_text: "Start it without any words after its name.",
    show_details: "Show details",
    hide_details: "Hide details",

    busy: "Setup is running already. Wait until it has finished, and try again.",
    no_administrator: "This needs the rights of an administrator, and Windows does not ask for \
                       them on this PC. Sign in with the account of an administrator, and start \
                       setup there.",
    windows_says: "Windows says: {message}",
    journal_of: "Setup {version} has begun something here and has not finished it. Start that \
                 version of setup again, or a newer one.",
    journal_of_unknown: "A newer setup has begun something here and has not finished it. Download \
                         the newest version of setup and start it.",
    not_ours: "Setup has not created this, so it leaves it alone: {path}",
    damaged: "Files of Tasklumen are damaged or missing. Download setup again and start it.",
    blocked: "{file} cannot run on this PC. A security program or a rule of your organisation may \
              block it.",
    service_is_silent: "The service of Tasklumen does not answer.",
    app_stayed: "Tasklumen could not be closed.",
    no_user: "Nobody is signed in here, so the new version cannot show that it works.",
    not_proven: "The new version did not work on this PC.",
    package: "The update is damaged, or it does not come from the makers of Tasklumen.",
    not_local: "The update must be on a drive of this PC.",
    too_old: "This version must not be installed any more. Download the newest one.",
    newer_is_there: "The newer version {installed} is installed.",
    step_failed: "One of the steps did not work.",
    only_installed: "Only the copy in the folder for programs can do this.",
    only_without_administrator: "A copy only for you is installed without administrator rights. \
                                 Start setup in the normal way.",
    safe_mode: "Windows is in safe mode.",
    unusual_path: "The path of the folder for programs has letters that a scheduled task of \
                   Windows cannot use.",
    path_filter: "Another tool has changed how Windows starts its Task Manager.",
    policy: "Your organisation does not allow you to open a task manager.",
    app_locker: "This PC has rules for which programs may run. They could block Tasklumen at any \
                 time, and then no task manager would open.",
    other_tool: "This tool opens instead of Windows Task Manager, and you have not agreed to give \
                 it up: {tool}",
};
