//! 设置里联网相关项的测试：代理的方式和地址。

use super::*;
use crate::app::input::context_menu::{MenuCommand, MenuTarget};
use crate::app::settings::ProxyMode;

#[test]
fn the_proxy_is_chosen_from_a_menu_or_typed() {
    let mut app = blank_app(false);
    app.open_settings();
    app.settings_show_page(SettingsPage::General);
    paint(&mut app);
    app.settings_open_menu(Setting::Proxy);
    assert_eq!(
        app.overlays.context_menu.as_ref().map(|m| &m.target),
        Some(&MenuTarget::Proxy)
    );
    assert!(app.menu_checked(MenuCommand::ProxyMode(ProxyMode::DEFAULT)));

    // 地址无效时留在输入框中说明原因；有效的地址写入配置，显示时不带用户名和密码。
    app.run_menu_command(MenuCommand::ProxyMode(ProxyMode::Custom));
    app.edit_field(|f| f.insert("proxy.example"));
    app.settings_commit_field();
    assert!(app.settings.error.is_some());
    app.edit_field(|f| {
        f.select_all();
        f.insert("http://u:p@127.0.0.1:9/")
    });
    paint(&mut app);
    app.settings_commit_field();
    assert_eq!(
        app.config.network_proxy.as_deref(),
        Some("http://u:p@127.0.0.1:9/")
    );
    assert_eq!(app.proxy_mode(), ProxyMode::Custom);
    assert_eq!(app.proxy_text(), "http://127.0.0.1:9");
    assert!(app.settings.changed.contains(&Setting::Proxy));

    // 换成「环境变量」时去掉地址；默认的方式不写入配置。
    app.settings_open_menu(Setting::Proxy);
    app.run_menu_command(MenuCommand::ProxyMode(ProxyMode::Environment));
    assert_eq!(app.config.network_proxy, None);
    let written = (ProxyMode::DEFAULT != ProxyMode::Environment).then_some(false);
    assert_eq!(app.config.system_proxy, written);
    assert_eq!(app.proxy_mode(), ProxyMode::Environment);
    app.settings_reset(Setting::Proxy);
    assert_eq!(
        (app.config.network_proxy, app.config.system_proxy),
        (None, None)
    );
}
