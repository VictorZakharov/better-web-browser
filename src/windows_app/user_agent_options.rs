//! Browser-owned User-Agent choice; the saved mode applies on the next launch.

use super::*;
use better_web_browser::branding::UserAgentMode;
use better_web_browser::renderer_budget::RendererBudget;

pub(super) const ID_OPTIONS: usize = 1008;
const ID_UA_BREEZE: usize = 1501;
const ID_UA_CHROME: usize = 1502;
const ID_UA_FIREFOX: usize = 1503;
const ID_MEMORY_STANDARD: usize = 1511;
const ID_MEMORY_GRAPHICS: usize = 1512;
const MF_STRING: u32 = 0;
const MF_CHECKED: u32 = 0x0008;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x0100;

const CHOICES: [(usize, UserAgentMode); 3] = [
    (ID_UA_BREEZE, UserAgentMode::Breeze),
    (ID_UA_CHROME, UserAgentMode::Chrome),
    (ID_UA_FIREFOX, UserAgentMode::Firefox),
];

const MEMORY_CHOICES: [(usize, RendererBudget); 2] = [
    (ID_MEMORY_STANDARD, RendererBudget::Standard),
    (ID_MEMORY_GRAPHICS, RendererBudget::Graphics),
];

fn budget_for_command(command: usize) -> Option<RendererBudget> {
    MEMORY_CHOICES
        .iter()
        .find_map(|(id, budget)| (*id == command).then_some(*budget))
}

fn mode_for_command(command: usize) -> Option<UserAgentMode> {
    CHOICES
        .iter()
        .find_map(|(id, mode)| (*id == command).then_some(*mode))
}

impl BrowserState {
    /// Adds both groups of choices. An error names the call that failed.
    unsafe fn append_choices(
        menu: Hmenu,
        selected: UserAgentMode,
        selected_budget: RendererBudget,
    ) -> Result<(), String> {
        for (id, mode) in CHOICES {
            let label = wide(mode.label());
            let flags = MF_STRING | if mode == selected { MF_CHECKED } else { 0 };
            if AppendMenuW(menu, flags, id, label.as_ptr()) == 0 {
                return Err(last_error("add User-Agent option"));
            }
        }
        for (id, budget) in MEMORY_CHOICES {
            let label = wide(budget.label());
            let flags = MF_STRING
                | if budget == selected_budget {
                    MF_CHECKED
                } else {
                    0
                };
            if AppendMenuW(menu, flags, id, label.as_ptr()) == 0 {
                return Err(last_error("add renderer budget option"));
            }
        }
        Ok(())
    }

    unsafe fn choose_memory_budget(&mut self, budget: RendererBudget) {
        if let Err(error) = super::memory_preferences::save(&self.app.profile, budget) {
            self.set_status(&format!("Could not save renderer memory budget: {error}"));
            return;
        }
        self.app.selected_memory_budget.set(budget);
        let message = wide(&format!(
            "Saved {}. Restart Breeze to apply the budget. This is a per-renderer limit; multiple tabs can use more memory in total.",
            budget.label()
        ));
        let title = wide("Breeze Options");
        MessageBoxW(self.window, message.as_ptr(), title.as_ptr(), 0);
    }

    unsafe fn choose_user_agent_mode(&mut self, mode: UserAgentMode) {
        if let Err(error) = user_agent_preferences::save(&self.app.profile, mode) {
            self.set_status(&format!("Could not save User-Agent option: {error}"));
            return;
        }
        self.app.selected_user_agent_mode.set(mode);
        let message = wide(&format!(
            "Saved {} as the User-Agent mode. Restart Breeze to apply it to requests, pages, and workers.",
            mode.label()
        ));
        let title = wide("Breeze Options");
        MessageBoxW(self.window, message.as_ptr(), title.as_ptr(), 0);
    }

    pub(super) unsafe fn open_user_agent_options(&mut self) {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            self.set_status(&last_error("create User-Agent options menu"));
            return;
        }
        let selected = self.app.selected_user_agent_mode.get();
        let selected_budget = self.app.selected_memory_budget.get();
        if let Err(error) = Self::append_choices(menu, selected, selected_budget) {
            self.set_status(&error);
            DestroyMenu(menu);
            return;
        }

        let mut bounds: Rect = std::mem::zeroed();
        if GetWindowRect(self.controls.options, &mut bounds) == 0 {
            self.set_status(&last_error("locate Options button"));
            DestroyMenu(menu);
            return;
        }
        SetForegroundWindow(self.window);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            bounds.left,
            bounds.bottom,
            0,
            self.window,
            null(),
        ) as usize;
        DestroyMenu(menu);
        if let Some(budget) = budget_for_command(command) {
            if budget != selected_budget {
                self.choose_memory_budget(budget);
            }
            return;
        }
        if let Some(mode) = mode_for_command(command).filter(|mode| *mode != selected) {
            self.choose_user_agent_mode(mode);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_commands_select_only_known_modes() {
        assert_eq!(mode_for_command(ID_UA_BREEZE), Some(UserAgentMode::Breeze));
        assert_eq!(mode_for_command(ID_UA_CHROME), Some(UserAgentMode::Chrome));
        assert_eq!(
            mode_for_command(ID_UA_FIREFOX),
            Some(UserAgentMode::Firefox)
        );
        assert_eq!(mode_for_command(ID_GO), None);
        assert_eq!(mode_for_command(ID_MEMORY_GRAPHICS), None);
        assert_eq!(
            budget_for_command(ID_MEMORY_STANDARD),
            Some(RendererBudget::Standard)
        );
        assert_eq!(
            budget_for_command(ID_MEMORY_GRAPHICS),
            Some(RendererBudget::Graphics)
        );
        assert_eq!(budget_for_command(ID_UA_CHROME), None);
    }
}
