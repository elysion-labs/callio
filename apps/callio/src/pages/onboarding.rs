//! The way from the first start to the rooms.

use nsh_core::prelude::*;

use crate::{
    pages::settings,
    session::{Dialog, Page, Session},
    setup::Field,
    ui::{self, Icon, Variant, motion},
    updates::Search,
};

const STEPS: u8 = 4;

pub(crate) fn welcome(session: Session) -> AnyElement {
    page(
        view()
            .items_center()
            .gap_4()
            .child(ui::icon(Icon::Hello, 96.0))
            .child(ui::heading("和朋友开口就聊"))
            .child(
                ui::hint(
                    "Callio 连接到你们自己的服务器。请准备好邀请链接，或者服务器的地址和指纹。",
                )
                .text_center(),
            )
            .child(
                ui::button(Variant::Primary, "连接服务器", move || {
                    session.show(Page::FindServer);
                })
                .w_full(),
            ),
    )
}

pub(crate) fn find_server(session: Session) -> AnyElement {
    let setup = session.setup;
    let submit = move || {
        dismiss_keyboard();
        session.find_server();
    };
    page(
        view()
            .gap_4()
            .child(steps(1))
            .child(ui::heading("连接服务器"))
            .child(ui::segments(
                "连接方式",
                [(false, "邀请链接"), (true, "手动填写")],
                move || setup.by_hand.get(),
                move |by_hand| {
                    setup.clear_problem();
                    setup.by_hand.set(by_hand);
                },
            ))
            .child(dynamic(move || {
                let form = view().gap_4();
                let form = if setup.by_hand.get() {
                    form.child(ui::field(
                        Icon::Server,
                        "服务器地址",
                        "voice.example.com",
                        setup.host,
                        move || setup.problem(Field::Host),
                        |input| input.keyboard_type(KeyboardType::Url),
                    ))
                    .child(ui::field(
                        Icon::Fingerprint,
                        "证书指纹",
                        "64 位十六进制",
                        setup.fingerprint,
                        move || setup.problem(Field::Fingerprint),
                        // Letters without the suggestions of a Chinese keyboard.
                        move |input| {
                            input
                                .keyboard_type(KeyboardType::Url)
                                .return_key_type(ReturnKeyType::Go)
                                .on_submit(move |_: &str| submit())
                        },
                    ))
                } else {
                    form.child(ui::field(
                        Icon::Invite,
                        "邀请链接",
                        "callio://…",
                        setup.link,
                        move || setup.problem(Field::Link),
                        move |input| {
                            input
                                .keyboard_type(KeyboardType::Url)
                                .return_key_type(ReturnKeyType::Go)
                                .on_submit(move |_: &str| submit())
                        },
                    ))
                    .child(ui::hint("链接里带有地址和指纹，不用另外输入。"))
                };
                motion::rise(form, 4.0, motion::BASE)
            }))
            .child(ui::error(move || setup.problem(Field::Form)))
            .child(actions(
                session,
                Page::Welcome,
                move || {
                    if setup.busy.get() {
                        "正在连接"
                    } else {
                        "下一步"
                    }
                },
                submit,
            )),
    )
}

/// The server does not tell which of the two is older, so neither may this.
fn what_to_do(newer: Option<&str>, search: Search) -> String {
    match (newer, search) {
        (Some(version), _) => {
            format!("有新版 Callio {version}，请更新后再试。如果还是不行，请联系管理员更新服务器。")
        }
        (None, Search::Runs) => "正在检查有没有新版 Callio…".to_owned(),
        (None, Search::Done) => {
            "Callio 暂时没有更新的版本。请联系管理员，确认服务器的版本。".to_owned()
        }
        (None, Search::Failed) => {
            "没能检查更新。请确认 Callio 和服务器都是最新版本，然后重试。".to_owned()
        }
        (None, Search::Never) => "请确认 Callio 和服务器都是最新版本，然后重试。".to_owned(),
    }
}

/// The server speaks another version. Either the app or the server has to be updated.
pub(crate) fn incompatible(session: Session) -> AnyElement {
    let newer = computed(move || session.update().map(|offer| offer.version));
    let what_to_do = move || what_to_do(newer.get().as_deref(), session.search());
    let again = move || {
        if session.setup.busy.get() {
            "正在连接"
        } else {
            "重试"
        }
    };
    page(
        view()
            .items_center()
            .gap_4()
            .child(ui::icon(Icon::Warning, 96.0))
            .child(ui::heading("版本不兼容"))
            .child(ui::hint("服务器和这个 Callio 的版本对不上，暂时不能进入房间。").text_center())
            .child(ui::hint(what_to_do).text_center())
            .child(dynamic(move || {
                let buttons = view().w_full().gap_3();
                if newer.get().is_none() {
                    return buttons
                        .child(ui::button(Variant::Primary, again, move || session.retry()));
                }
                buttons
                    .child(ui::button(Variant::Primary, "更新 Callio", move || {
                        session.open(Dialog::Update);
                    }))
                    .child(ui::button(Variant::Secondary, again, move || {
                        session.retry();
                    }))
            }))
            .child(ui::quiet_button("换个服务器", move || {
                session.show(Page::FindServer);
            })),
    )
}

pub(crate) fn sign_in(session: Session) -> AnyElement {
    let setup = session.setup;
    let owning = untracked(|| setup.owning());
    let submit = move || {
        dismiss_keyboard();
        session.sign_in();
    };
    let registering = move || owning || setup.registering.get();
    let title = move || match (owning, setup.registering.get()) {
        (true, _) => "创建所有者账号",
        (false, true) => "注册账号",
        (false, false) => "登录",
    };
    let server = untracked(|| setup.server(|info| info.name.clone())).unwrap_or_default();
    // A code that came with the link needs no field.
    let asks_code = setup.code.with_untracked(String::is_empty);
    let explanation = if owning && asks_code {
        "这台服务器还没有所有者。一次性密码显示在服务器启动的窗口里。".to_owned()
    } else if owning {
        "这台服务器还没有所有者，现在创建的账号就是所有者。".to_owned()
    } else {
        format!("已连接到“{server}”。")
    };
    let form = view()
        .gap_4()
        .child(steps(2))
        .child(
            view()
                .gap_1()
                .child(ui::heading(title))
                .child(ui::hint(explanation)),
        )
        .when(!owning, |v| {
            v.child(ui::segments(
                "账号",
                [(true, "注册"), (false, "登录")],
                move || setup.registering.get(),
                move |registering| {
                    setup.clear_problem();
                    setup.registering.set(registering);
                },
            ))
        })
        .child(when(
            move || {
                let wrong = setup.problem(Field::Code).is_some();
                setup.needs_code() && (asks_code || wrong)
            },
            move || {
                ui::field(
                    Icon::Key,
                    if owning {
                        "一次性密码"
                    } else {
                        "邀请码"
                    },
                    if owning {
                        "服务器窗口里的密码"
                    } else {
                        "管理员给你的邀请码"
                    },
                    setup.code,
                    move || setup.problem(Field::Code),
                    |input| input,
                )
            },
        ))
        .child(ui::field(
            Icon::Name,
            "名字",
            "别人看到的名字",
            setup.name,
            move || setup.problem(Field::Name),
            |input| input,
        ))
        .child(ui::field(
            Icon::Lock,
            "密码",
            "至少 8 位",
            setup.password,
            move || setup.problem(Field::Password),
            move |input| {
                input
                    .masked(true)
                    .return_key_type(ReturnKeyType::Go)
                    .on_submit(move |_: &str| submit())
            },
        ))
        .child(ui::error(move || setup.problem(Field::Form)))
        .child(actions(
            session,
            Page::FindServer,
            move || match (owning, registering()) {
                (true, _) => "创建",
                (false, true) => "注册",
                (false, false) => "登录",
            },
            submit,
        ));
    page(form)
}

pub(crate) fn choose_picture(session: Session) -> AnyElement {
    let account = move || session.snapshot(|s| s.account.clone().unwrap_or_default());
    // Only this: a button that is made again under the finger misses the press.
    let chosen = computed(move || account().avatar.is_some());
    let go_on = move || session.show(Page::CheckSound);
    page(
        view()
            .gap_4()
            .child(steps(3))
            .child(
                view()
                    .gap_1()
                    .child(ui::heading("选个头像"))
                    .child(ui::hint("朋友在房间里靠它认出你，以后也能在设置里换。")),
            )
            .child(
                view()
                    .items_center()
                    .gap_3()
                    .py_4()
                    .child(
                        ui::avatar_button(
                            128.0,
                            move || account().name,
                            move || session.picture(account().avatar),
                            move || session.pick_avatar(),
                        )
                        .child(ui::picture_badge()),
                    )
                    .child(ui::heading(move || account().name).number_of_lines(1)),
            )
            .child(
                view()
                    .flex_row()
                    .gap_3()
                    .child(dynamic(move || {
                        let (label, act): (_, Box<dyn Fn()>) = if chosen.get() {
                            ("换一张", Box::new(move || session.pick_avatar()))
                        } else {
                            ("跳过", Box::new(go_on))
                        };
                        ui::button(Variant::Secondary, label, act).flex_1()
                    }))
                    .child(dynamic(move || {
                        let (label, act): (_, Box<dyn Fn()>) = if chosen.get() {
                            ("下一步", Box::new(go_on))
                        } else {
                            ("选择图片", Box::new(move || session.pick_avatar()))
                        };
                        ui::button(Variant::Primary, label, act).flex_1()
                    })),
            ),
    )
}

pub(crate) fn check_sound(session: Session) -> AnyElement {
    page(
        view()
            .gap_4()
            .child(steps(4))
            .child(
                view()
                    .gap_1()
                    .child(ui::heading("检查声音"))
                    .child(ui::hint("说句话，绿条会跟着动。")),
            )
            .child(settings::microphone(session))
            .child(ui::meter(move || session.meter().level, None))
            .child(settings::speaker(session))
            .child(settings::chime_button(session))
            .child(ui::button(
                Variant::Primary,
                "进入房间列表",
                move || {
                    session.show(Page::Rooms);
                },
            )),
    )
}

/// How far the user is.
fn steps(current: u8) -> impl IntoElement {
    view()
        .flex_row()
        .gap_1p5()
        .role(AccessibilityRole::Image)
        .label(format!("第 {current} 步，共 {STEPS} 步"))
        .children((1..=STEPS).map(|step| {
            view().flex_1().h(px(4.0)).rounded_full().bg(move || {
                let theme = nsh_base::theme();
                if step <= current {
                    theme.primary
                } else {
                    theme.accent
                }
            })
        }))
}

fn actions(
    session: Session,
    back: Page,
    label: impl Fn() -> &'static str + Copy + 'static,
    submit: impl Fn() + 'static,
) -> impl IntoElement {
    let busy = move || session.setup.busy.get();
    view()
        .flex_row()
        .gap_3()
        .child(ui::button(Variant::Secondary, "返回", move || session.show(back)).flex_1())
        .child(
            ui::content_button(
                Variant::Primary,
                [
                    when(busy, ui::spinner).into_element(),
                    text(label).into_element(),
                ],
                submit,
            )
            .disabled(busy)
            .flex_1(),
        )
}

/// A narrow page in the middle, which scrolls when it is too tall.
fn page(content: View) -> AnyElement {
    scroll()
        .flex_1()
        .keyboard_dismiss_mode(KeyboardDismissMode::OnDrag)
        .keyboard_taps(KeyboardTaps::Handled)
        .child(
            view().min_h(relative(1.0)).justify_center().child(
                content
                    .w_full()
                    .max_w(px(420.0))
                    .self_center()
                    .px_5()
                    .py_6()
                    .when(!is_desktop(), |v| {
                        v.pt_safe_area_plus(px(24.0)).pb_safe_area_plus(px(24.0))
                    }),
            ),
        )
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_is_called_old_without_knowing() {
        for (newer, search, says) in [
            (None, Search::Never, "请确认 Callio 和服务器"),
            (None, Search::Runs, "正在检查"),
            (None, Search::Failed, "没能检查更新"),
            (None, Search::Done, "暂时没有更新的版本"),
            (Some("0.2.0"), Search::Done, "有新版 Callio 0.2.0"),
            // One that is known stays good when a later search fails.
            (Some("0.2.0"), Search::Failed, "有新版 Callio 0.2.0"),
        ] {
            let text = what_to_do(newer, search);
            assert!(text.contains(says), "{newer:?} {search:?}: {text}");
            assert!(!text.contains("后就能"), "nobody can promise that: {text}");
        }
    }
}
