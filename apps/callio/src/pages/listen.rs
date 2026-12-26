//! Plays music to the room, or sets how loud it is.

use std::time::Duration;

use callio_client::Source;
use nsh_core::prelude::*;

use super::dialogs::framed;
use crate::{
    session::{Playable, Playables, Session},
    ui::{self, Icon, Variant},
};

/// How often it looks which programs play something.
const LOOK_INTERVAL: Duration = Duration::from_secs(2);
const COLUMNS: u16 = 3;
const ICON: f32 = 32.0;

/// Who plays, as the dialog shows it.
#[derive(Debug, Clone, PartialEq)]
enum Shown {
    Nobody,
    Me,
    Other(String),
}

pub(super) fn listen(session: Session) -> AnyElement {
    let now = move || match session.who_plays() {
        None => Shown::Nobody,
        Some(_) if session.plays_to_room() => Shown::Me,
        Some(title) => Shown::Other(title),
    };
    let shown = signal(untracked(now));
    effect(move || {
        let now = now();
        // It keeps its content while it closes.
        if session.dialog_open() {
            shown.set(now);
        }
    });
    let shown = computed(move || shown.get());
    dynamic(move || match shown.get() {
        Shown::Nobody => choose(session),
        Shown::Me => playing(session, "你正在播放".to_owned(), true),
        Shown::Other(title) => playing(session, title, false),
    })
    .into_element()
}

/// Where the sound comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum From {
    Programs,
    Outputs,
}

fn choose(session: Session) -> AnyElement {
    let found = signal(None::<Playables>);
    let look = move || {
        spawn(async move {
            let mut now = session.playables().await;
            found.with_untracked(|known| {
                if let Some(known) = known {
                    keep_order(&mut now.programs, &known.programs);
                    keep_order(&mut now.outputs, &known.outputs);
                }
            });
            if found.with_untracked(|known| known.as_ref() != Some(&now)) {
                found.set(Some(now));
            }
        });
    };
    look();
    set_interval(LOOK_INTERVAL, look);

    let from = signal(From::Programs);
    let options = computed(move || {
        found.with(|found| {
            let found = found.as_ref()?;
            Some(match from.get() {
                From::Programs => found.programs.clone(),
                From::Outputs => found.outputs.clone(),
            })
        })
    });
    let picked = signal(None::<Source>);
    // What is heard is most likely meant. Nothing else is chosen for the user, so that
    // nobody shares something by accident.
    let chosen = computed(move || {
        options.with(|options| {
            let mut options = options.iter().flatten();
            let picked = picked.get();
            let mut there = options.clone();
            let there = there.find(|option| Some(&option.source) == picked.as_ref());
            let option = there.or_else(|| options.find(|option| option.sounds));
            option.map(|option| option.source.clone())
        })
    });
    let board = view()
        .role(AccessibilityRole::Radiogroup)
        .label("播放哪里的声音")
        .grid()
        .grid_cols(COLUMNS)
        .gap_2()
        .children([each(
            move || options.get().unwrap_or_default(),
            |option: &Playable| option.source.clone(),
            move |option, _| pad(option, chosen, move |source| picked.set(Some(source))),
        )]);
    let nothing = when(
        move || options.with(|options| options.as_ref().is_some_and(Vec::is_empty)),
        || ui::hint("先打开要播放的程序"),
    );
    let start = ui::button(Variant::Primary, "开始", move || {
        if let Some(source) = chosen.get_untracked() {
            session.play(source);
        }
    })
    .disabled(move || chosen.with(Option::is_none));
    // Only the board scrolls, however much there is to choose from.
    let top = view()
        .gap_4()
        .flex_shrink_0()
        .child(ui::modal_title("一起听", move || session.close()))
        .child(ui::segments(
            "播放哪里的声音",
            [(From::Programs, "程序"), (From::Outputs, "输出设备")],
            move || from.get(),
            move |value| from.set(value),
        ));
    framed(
        top,
        view().child(board).child(nothing),
        Some(start.into_element()),
    )
}

/// What starts or stops to sound stays where it is, so that nothing moves under the
/// pointer.
fn keep_order(now: &mut [Playable], known: &[Playable]) {
    now.sort_by_key(|option| {
        let mut known = known.iter();
        let place = known.position(|before| before.source == option.source);
        place.unwrap_or(usize::MAX)
    });
}

fn pad(
    option: ReadSignal<Playable>,
    chosen: Memo<Option<Source>>,
    on_choose: impl Fn(Source) + 'static,
) -> impl IntoElement {
    let Playable {
        source, name, icon, ..
    } = option.get_untracked();
    let drawing = match icon {
        Some(icon) => image(icon)
            .size(px(ICON))
            .accessibility_elements_hidden(true)
            .into_element(),
        None => {
            let shape = match source {
                Source::Program(_) => Icon::Listen,
                Source::Output(_) | Source::Everything => Icon::Speaker,
            };
            ui::icon(shape, ICON).into_element()
        }
    };
    let sounds = move || option.with(|option| option.sounds);
    let about = text(move || {
        if sounds() {
            "正在出声"
        } else {
            "没有声音"
        }
    })
    .text_xs()
    .number_of_lines(1)
    .text_color(move || if sounds() { ui::success() } else { ui::muted() });
    let is_chosen = computed({
        let source = source.clone();
        move || chosen.with(|chosen| chosen.as_ref() == Some(&source))
    });
    ui::option_pad(
        drawing,
        name,
        about,
        move || is_chosen.get(),
        move || on_choose(source.clone()),
    )
}

/// How loud it is, and the end of it for those who may.
fn playing(session: Session, title: String, mine: bool) -> AnyElement {
    let volume = if mine {
        ui::slider(
            Icon::Speaker,
            "发给大家的音量",
            (0, 100, 5),
            "%",
            move || session.preferences(|p| p.share_volume),
            move |volume| session.prefer(|p| p.share_volume = volume),
        )
        .into_element()
    } else {
        ui::slider(
            Icon::Speaker,
            "音量",
            (0, 100, 5),
            "%",
            move || session.preferences(|p| p.listen_volume),
            move |volume| session.prefer(|p| p.listen_volume = volume),
        )
        .into_element()
    };
    let stop = when(
        move || mine || session.role().manages(),
        move || {
            ui::button(Variant::Danger, "停止播放", move || {
                session.stop_playing()
            })
        },
    );
    framed(
        ui::modal_title(title, move || session.close()),
        view().child(volume),
        Some(stop.into_element()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_stay_where_they_were() {
        let option = |id| Playable {
            source: Source::Program(id),
            name: id.to_string(),
            icon: None,
            sounds: false,
        };
        let mut now = [4, 3, 1].map(option);
        keep_order(&mut now, &[1, 2, 3].map(option));
        assert_eq!(now, [1, 3, 4].map(option));
    }
}
