//! The names of users.

use super::risky::Risky;
use crate::os::Name;
use std::time::Duration;
use tasklumen_ipc::win::sid::Sid;
use tasklumen_ipc::win::wide::from_units;
use windows::Win32::Security::{LookupAccountSidW, SID_NAME_USE};
use windows::core::{PCWSTR, PWSTR};

/// In the network of a company, the answer comes from another PC.
const PATIENCE: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
pub(super) struct Accounts(Risky);

impl Accounts {
    /// The PC or domain and the name, or the number of the user if Windows does not know him or
    /// does not answer in time.
    pub(super) fn name_of(&self, user: Sid) -> Name {
        let name = self.0.ask(PATIENCE, move || look_up(&user)).flatten();
        Name::new(&name.unwrap_or_else(|| user.to_string()))
    }
}

fn look_up(user: &Sid) -> Option<String> {
    // Neither can be longer than 256 characters.
    let (mut name, mut domain) = ([0_u16; 300], [0_u16; 300]);
    let (mut name_length, mut domain_length) = (300, 300);
    let mut kind = SID_NAME_USE::default();
    // SAFETY: null stands for this PC. The user, the lengths and the kind outlive the call, and
    // Windows may write as many characters as the two lengths say.
    unsafe {
        LookupAccountSidW(
            PCWSTR::null(),
            user.psid(),
            Some(PWSTR(name.as_mut_ptr())),
            &raw mut name_length,
            Some(PWSTR(domain.as_mut_ptr())),
            &raw mut domain_length,
            &raw mut kind,
        )
    }
    .ok()?;
    let [domain, name] = [&domain, &name].map(|units| from_units(units));
    let [domain, name] = [&domain, &name].map(|text| text.to_string_lossy());
    Some(if domain.is_empty() {
        name.into_owned()
    } else {
        format!("{domain}\\{name}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasklumen_ipc::win::token::Token;

    #[test]
    fn a_user_has_a_name_and_a_stranger_his_number() {
        let accounts = Accounts::default();
        let this = Token::of_this_process().unwrap().facts().unwrap().user;
        let name = accounts.name_of(this);
        let expected = std::env::var("USERNAME").unwrap().to_lowercase();
        let found = name.s.as_str().to_lowercase();
        assert!(found.ends_with(&format!("\\{expected}")), "{found}");
        // A service of Windows that has no account.
        let nobody = accounts.name_of(Sid::TRUSTED_INSTALLER);
        assert!(nobody.s.as_str().contains("TrustedInstaller"));
    }
}
