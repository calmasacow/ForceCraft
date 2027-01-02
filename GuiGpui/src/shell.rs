//! Which server, user and workspace the window works with, and the panels that
//! edit and switch them.

use crate::path_input::PathInput;
use crate::{tree, Browser, ACCENT, BORDER, ERROR, HOVER, MUTED, PANEL, SELECTION, TEXT};
use forcecraft_client::net::ServerAddr;
use forcecraft_client::session::Config;
use gpui::{
    div, prelude::*, px, relative, rgb, App, Context, Div, Entity, FontWeight, Role, SharedString,
    Stateful, Window,
};
use std::net::IpAddr;

/// The same bound the server puts on a workspace name.
const MAX_NAME: usize = 256;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Connection {
    pub server: String,
    pub user: String,
    pub workspace: String,
}

impl Connection {
    pub fn of(cfg: &Config) -> Self {
        let scheme = if cfg.addr.tls { "ssl:" } else { "" };
        Self {
            server: format!("{scheme}{}", cfg.addr.key()),
            user: cfg.user.clone(),
            workspace: cfg.client.clone(),
        }
    }

    /// Checks the three values and puts them into a copy of `startup`, so
    /// certificate and ticket handling stay as configured outside the window.
    pub fn config(&self, startup: &Config) -> Result<Config, String> {
        let addr = ServerAddr::parse(&self.server)?;
        let blank = |c: char| c.is_whitespace() || c.is_control();
        if addr.host.is_empty() || addr.host.contains(blank) || addr.port == 0 {
            return Err(format!(
                "Server: '{}' needs a host and a port",
                self.server.trim()
            ));
        }
        // Tickets are stored per host and port, without the scheme. Dropping
        // `ssl:` here would send the ticket of a TLS server in the clear.
        let local = addr.host.eq_ignore_ascii_case("localhost")
            || addr.host.parse().is_ok_and(|ip: IpAddr| ip.is_loopback());
        if !addr.tls && !local && addr != startup.addr {
            return Err(format!(
                "Server: put ssl: before {}. Only P4PORT can choose an unencrypted remote server",
                addr.key()
            ));
        }
        let user = self.user.trim();
        if user.is_empty() || user.len() > MAX_NAME || user.contains(char::is_control) {
            return Err(format!(
                "User: enter a name of at most {MAX_NAME} bytes on one line"
            ));
        }
        let workspace = self.workspace.trim();
        if workspace.is_empty()
            || workspace.len() > MAX_NAME
            || matches!(workspace, "." | "..")
            || workspace.contains("...")
            || workspace.contains(|c| blank(c) || "/\\@#*%\"".contains(c))
        {
            return Err(
                "Workspace: enter a name without spaces, slashes, '...' or any of @ # * % \""
                    .into(),
            );
        }
        Ok(Config {
            addr,
            user: user.into(),
            client: workspace.into(),
            ..startup.clone()
        })
    }
}

/// The editable form of a [`Connection`].
pub struct Fields {
    pub server: Entity<PathInput>,
    pub user: Entity<PathInput>,
    pub workspace: Entity<PathInput>,
}

impl Fields {
    pub fn new(from: Connection, cx: &mut Context<Browser>) -> Self {
        let mut field = |id, label, text| {
            let field = cx.new(|cx| PathInput::new(id, label, text, cx));
            cx.subscribe(&field, Browser::connection_event).detach();
            field
        };
        Self {
            server: field("server", "Server", from.server),
            user: field("user", "User", from.user),
            workspace: field("workspace", "Workspace", from.workspace),
        }
    }

    pub fn read(&self, cx: &App) -> Connection {
        let text = |field: &Entity<PathInput>| field.read(cx).text().to_string();
        Connection {
            server: text(&self.server),
            user: text(&self.user),
            workspace: text(&self.workspace),
        }
    }

    pub fn write(&self, to: &Connection, window: &mut Window, cx: &mut Context<Browser>) {
        for (field, text) in [
            (&self.server, &to.server),
            (&self.user, &to.user),
            (&self.workspace, &to.workspace),
        ] {
            field.update(cx, |field, cx| field.set_text(text, window, cx));
        }
    }
}

pub fn fields(browser: &Browser, cx: &mut Context<Browser>) -> Div {
    let Fields {
        server,
        user,
        workspace,
    } = &browser.fields;
    let busy = browser.running.is_some();
    div()
        .flex()
        .items_end()
        .gap_3()
        .child(labelled("Server", server))
        .child(labelled("User", user))
        .child(labelled("Workspace", workspace))
        .child(
            button("find-workspaces", "Find", !busy)
                .aria_label("Find workspaces of this user")
                .on_click(cx.listener(|this, _, _, cx| this.discover(cx))),
        )
        .child(
            button(
                "edit-workspace",
                "Edit",
                !busy && browser.editor.is_none() && browser.stream_editor.is_none(),
            )
            .aria_label("Create or edit this workspace")
            .on_click(cx.listener(|this, _, window, cx| this.open_editor(window, cx))),
        )
}

/// The workspaces the server reported. Choosing one only fills in the field.
fn found(browser: &Browser, cx: &mut Context<Browser>) -> Vec<Stateful<Div>> {
    let names = browser.found.iter().flat_map(|found| &found.names);
    names
        .enumerate()
        .map(|(ix, name)| {
            let chosen = name.clone();
            div()
                .id(("found", ix))
                .debug_selector(|| format!("found-{ix}"))
                .focusable()
                .tab_stop(true)
                .role(Role::Button)
                .aria_label(format!("Use workspace {name}"))
                .flex_none()
                .px_3()
                .py_1()
                .rounded_md()
                .border_2()
                .border_color(rgb(PANEL))
                .hover(|s| s.bg(rgb(HOVER)))
                .focus_visible(|s| s.border_color(rgb(ACCENT)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    let field = this.fields.workspace.clone();
                    field.update(cx, |field, cx| field.set_text(&chosen, window, cx));
                }))
                .child(div().truncate().child(name.clone()))
        })
        .collect()
}

pub fn button(id: &'static str, label: impl Into<SharedString>, enabled: bool) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .debug_selector(|| id.into())
        .focusable()
        .tab_stop(true)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .px_3()
        .py_2()
        .rounded_md()
        .border_2()
        .border_color(rgb(BORDER))
        .focus_visible(|s| s.border_color(rgb(ACCENT)))
        .when(!enabled, |s| s.opacity(0.5))
        .when(enabled, |s| s.cursor_pointer().hover(|s| s.bg(rgb(HOVER))))
        .child(label)
}

pub fn labelled(label: &'static str, field: &Entity<PathInput>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(div().pb_1().text_sm().text_color(rgb(MUTED)).child(label))
        .child(field.clone())
}

/// Lists every connection that is remembered or has answered in this window.
/// Choosing one only fills in the fields; it never contacts the server.
pub fn sidebar(browser: &Browser, cx: &mut Context<Browser>) -> Div {
    let current = browser.fields.read(cx);
    let items = browser.known.iter().enumerate().flat_map(|(ix, item)| {
        let selected = *item == current;
        let origin = format!("{} on {}", item.user, item.server);
        let keep = !browser.remembered.contains(item);
        let label = if keep { "Remember" } else { "Forget" };
        let change = item.clone();
        let history = div()
            .id(("history", ix))
            .debug_selector(|| format!("history-{ix}"))
            .focusable()
            .tab_stop(true)
            .role(Role::Button)
            .aria_label(format!("{label} workspace {}, {origin}", item.workspace))
            .flex_none()
            .px_3()
            .rounded_md()
            .border_2()
            .border_color(rgb(PANEL))
            .text_sm()
            .text_color(rgb(MUTED))
            .focus_visible(|s| s.border_color(rgb(ACCENT)))
            .when(browser.syncing, |s| s.opacity(0.5))
            .when(!browser.syncing, |s| {
                s.cursor_pointer().hover(|s| s.bg(rgb(HOVER)))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sync_history(Some((change.clone(), keep)), cx)
            }))
            .child(label);
        let switch = div()
            .id(("connection", ix))
            .debug_selector(|| format!("connection-{ix}"))
            .focusable()
            .tab_stop(true)
            .role(Role::Button)
            .aria_label(format!("Switch to workspace {}, {origin}", item.workspace))
            .aria_selected(selected)
            // Keep the full height, so a long list scrolls.
            .flex_none()
            .px_3()
            .py_2()
            .rounded_md()
            .border_2()
            .border_color(rgb(if selected { SELECTION } else { PANEL }))
            .when(selected, |s| s.bg(rgb(SELECTION)))
            .when(!selected, |s| s.hover(|s| s.bg(rgb(HOVER))))
            .focus_visible(|s| s.border_color(rgb(ACCENT)))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.switch(ix, window, cx)))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(item.workspace.clone()),
            )
            .child(
                div()
                    .truncate()
                    .text_sm()
                    .text_color(rgb(if selected { TEXT } else { MUTED }))
                    .child(origin),
            );
        [switch, history]
    });
    let connections = div()
        .id("connections")
        .role(Role::Navigation)
        .aria_label("Connections")
        .flex()
        .flex_col()
        .flex_none()
        .gap_1()
        .max_h(relative(0.45))
        .p_2()
        .overflow_y_scroll()
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(
            div()
                .px_3()
                .py_1()
                .text_sm()
                .text_color(rgb(MUTED))
                .child("Connections"),
        )
        .children(browser.history_error.clone().map(|error| {
            div()
                .id("history-error")
                .debug_selector(|| "history-error".into())
                .role(Role::Alert)
                .aria_label(error.clone())
                .flex_none()
                .px_3()
                .text_sm()
                .text_color(rgb(ERROR))
                .child(error)
        }))
        .children(items)
        .children(browser.found.as_ref().map(|found| {
            div()
                .flex_none()
                .px_3()
                .pt_3()
                .pb_1()
                .text_sm()
                .text_color(rgb(MUTED))
                .child(format!("Workspaces of {}", found.user))
        }))
        .children(found(browser, cx));
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(240.))
        .bg(rgb(PANEL))
        .border_r_1()
        .border_color(rgb(BORDER))
        .child(connections)
        .child(tree::render(browser, cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::tests::test_config;

    #[test]
    fn a_connection_is_checked_and_keeps_the_startup_security() {
        let mut startup = test_config(1666);
        startup.addr = ServerAddr::parse("plain.example:1666").unwrap();
        startup.ca_file = Some("/ca.pem".into());
        let with = |server: &str, user: &str, workspace: &str| {
            Connection {
                server: server.into(),
                user: user.into(),
                workspace: workspace.into(),
            }
            .config(&startup)
        };

        let cfg = with(" ssl:[2001:db8::1]:1666 ", " ann ", " ann-dev ").unwrap();
        assert!(cfg.addr.tls && !cfg.insecure && cfg.password.is_none());
        assert_eq!(cfg.ca_file, startup.ca_file);
        assert_eq!(cfg.tickets, startup.tickets);
        assert_eq!(cfg.trust, startup.trust);
        let shown = Connection::of(&cfg);
        assert_eq!(shown.server, "ssl:[2001:db8::1]:1666");
        assert_eq!((&*shown.user, &*shown.workspace), ("ann", "ann-dev"));

        // Unencrypted: this machine, or exactly what P4PORT named.
        for server in [
            "localhost:1",
            "127.0.0.1:1",
            "[::1]:1",
            "plain.example:1666",
        ] {
            assert!(with(server, "ann", "ws").is_ok(), "{server}");
        }
        for server in [
            "other.example:1666",
            "tcp:other.example:1666",
            "plain.example:1667",
            "127.0.0.1.example:1",
            "ssl:host",
            "ssl:host:0",
            "ssl:ho st:1",
            "ssl:[]:1",
            "",
        ] {
            assert!(with(server, "ann", "ws").is_err(), "{server}");
        }
        for user in ["", "  ", "a\nb", &"u".repeat(MAX_NAME + 1)] {
            assert!(with("ssl:h:1", user, "ws").is_err(), "{user:?}");
        }
        for name in [
            "", " ", "..", "a b", "a/b", "a\\b", "a...", "a@1", "a#1", "*",
        ] {
            assert!(with("ssl:h:1", "ann", name).is_err(), "{name:?}");
        }
    }
}
