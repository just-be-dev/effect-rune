//! Per-node motion (docs/DESIGN.md section 4.7): the `enter`, `exit`, `layout` and `matched`
//! style props, with rune-luau's strings.
//!
//! An `enter` or `exit` is parts separated by spaces, each a name and, after a colon, its
//! amount: `"fade slide-up:24"`. `fade[:opacity]` (0), `scale[:s]` (0.95), `slide-up`,
//! `slide-down`, `slide-left` and `slide-right[:points]` (8) and `blur[:sigma]` (1.5) say what
//! the node looks like while absent; `spring:<secs>[:<bounce>]` times that side
//! (`El::transition_motion`). A slide names the way the node moves: `enter: "slide-up"` rises
//! into place and `exit: "slide-up"` rises out. `none`, alone, shows or removes the node at once.
//!
//! The parser follows rune-luau's `ui/motion.rs` (MIT, same rules and defaults), which Rune does
//! not export; reduced motion is left to Rune.

use rune::{Anim, Effect, El, Spring, Transition, Vec2};

use crate::protocol::Style;

/// One side of a presence transition: how the node looks absent and the spring that times it,
/// or `None`: the node shows or goes at once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Presence {
    Animated {
        effect: Effect,
        spring: Option<Spring>,
    },
    None,
}

/// Parses an `enter` (`exit = false`) or `exit` string.
pub fn parse_presence(s: &str, exit: bool) -> Result<Presence, String> {
    let prop = if exit { "exit" } else { "enter" };
    let mut effect = Effect::IDENTITY;
    let mut spring = None;
    let parts: Vec<&str> = s.split_ascii_whitespace().collect();
    match parts.as_slice() {
        [] => {
            return Err(format!(
                "{prop} must name at least one part, such as \"fade\""
            ));
        }
        ["none"] => return Ok(Presence::None),
        many if many.contains(&"none") => {
            return Err(format!(
                "{prop}: none can't be combined with other parts, got {s:?}"
            ));
        }
        _ => {}
    }
    for part in parts {
        let mut args = part.split(':');
        let name = args.next().unwrap_or_default();
        let args: Vec<&str> = args.collect();
        let amount = |default: f32| -> Result<f32, String> {
            match args.as_slice() {
                [] => Ok(default),
                [a] => a
                    .parse::<f32>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or_else(|| format!("{prop}: {name} takes a number, got {a:?}")),
                _ => Err(format!("{prop}: {name} takes one amount, got {part:?}")),
            }
        };
        // An entrance starts on the far side of where it is heading; an exit ends there.
        let toward = |x: f32, y: f32, d: f32| {
            let d = if exit { d } else { -d };
            Vec2::new(x * d, y * d)
        };
        let part_effect = match name {
            "fade" => Effect::opacity(amount(0.0)?.clamp(0.0, 1.0)),
            "scale" => {
                let n = amount(0.95)?;
                if n <= 0.0 {
                    return Err(format!("{prop}: scale must be above 0, got {n}"));
                }
                Effect::scale(n)
            }
            "blur" => Effect::blur(amount(1.5)?.max(0.0)),
            "slide-up" => Effect {
                offset: toward(0.0, -1.0, amount(8.0)?),
                ..Effect::IDENTITY
            },
            "slide-down" => Effect {
                offset: toward(0.0, 1.0, amount(8.0)?),
                ..Effect::IDENTITY
            },
            "slide-left" => Effect {
                offset: toward(-1.0, 0.0, amount(8.0)?),
                ..Effect::IDENTITY
            },
            "slide-right" => Effect {
                offset: toward(1.0, 0.0, amount(8.0)?),
                ..Effect::IDENTITY
            },
            "spring" => {
                spring = Some(parse_spring(prop, part, &args)?);
                continue;
            }
            other => {
                return Err(format!(
                    "{prop}: unknown part {other:?} (fade, scale, blur, slide-up, slide-down, \
                     slide-left, slide-right, spring, or none alone)"
                ));
            }
        };
        effect = effect.combined(part_effect);
    }
    Ok(Presence::Animated { effect, spring })
}

/// `spring:<secs>[:<bounce>]`: a positive duration under 10 000 seconds, a bounce in (-1, 1).
fn parse_spring(prop: &str, part: &str, args: &[&str]) -> Result<Spring, String> {
    let num = |s: &str| s.parse::<f32>().ok().filter(|n| n.is_finite());
    let (secs, bounce) = match args {
        [secs] => (num(secs), Some(0.0)),
        [secs, bounce] => (num(secs), num(bounce)),
        _ => (None, None),
    };
    match (secs, bounce) {
        (Some(d), Some(b)) => spring(d, b).ok_or_else(|| {
            format!(
                "{prop}: {part:?} must be spring:<secs>[:<bounce>], with secs above 0 and \
                 bounce between -1 and 1"
            )
        }),
        _ => Err(format!("{prop}: {part:?} must be spring:<secs>[:<bounce>]")),
    }
}

/// A spring of `duration` seconds and `bounce`, if both are in range.
pub(crate) fn spring(duration: f32, bounce: f32) -> Option<Spring> {
    (duration > 0.0 && duration < 1e4 && bounce > -1.0 && bounce < 1.0)
        .then(|| Spring::new(duration, bounce))
}

/// Puts `enter` and `exit` on `e`. A side that isn't given fades on its default spring.
fn apply_presence(e: El, enter: Option<Presence>, exit: Option<Presence>) -> El {
    if enter.is_none() && exit.is_none() {
        return e;
    }
    let base = Transition::opacity();
    let side = |p: Option<Presence>, absent: Effect| match p {
        None => (absent, None),
        Some(Presence::None) => (Effect::IDENTITY, Some(Anim::INSTANT)),
        Some(Presence::Animated { effect, spring }) => (effect, spring.map(Anim::from)),
    };
    let (insertion, enter_anim) = side(enter, base.insertion);
    let (removal, exit_anim) = side(exit, base.removal);
    let e = e.transition(Transition {
        insertion,
        removal,
        ..base
    });
    if enter_anim.is_none() && exit_anim.is_none() {
        return e;
    }
    e.transition_motion(
        enter_anim.unwrap_or(base.springs.enter.into()),
        exit_anim.unwrap_or(base.springs.exit.into()),
    )
}

/// Applies `enter`, `exit`, `layout` and `matched`. A string that does not parse is logged and
/// left out; the node still renders.
pub(crate) fn apply_motion(mut el: El, s: &Style) -> El {
    let side = |v: &Option<String>, exit: bool| {
        v.as_deref().and_then(|v| match parse_presence(v, exit) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("effect-rune: {e}");
                None
            }
        })
    };
    el = apply_presence(el, side(&s.enter, false), side(&s.exit, true));
    match s.layout {
        Some(true) => el = el.animate_layout(),
        Some(false) => el = el.frame_motion(Anim::INSTANT),
        None => {}
    }
    if let Some(id) = &s.matched {
        el = el.matched(id.clone());
    }
    el
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(s: &str, exit: bool) -> (Effect, Option<Spring>) {
        match parse_presence(s, exit).unwrap() {
            Presence::Animated { effect, spring } => (effect, spring),
            Presence::None => panic!("{s} parsed as none"),
        }
    }

    #[test]
    fn parts_combine_with_defaults_and_amounts() {
        let (e, spring) = effect("fade slide-up:24", false);
        assert_eq!(e.opacity, 0.0);
        // An entrance that rises starts below its place.
        assert_eq!(e.offset, Vec2::new(0.0, 24.0));
        assert!(spring.is_none());

        let (e, _) = effect("slide-up", true);
        assert_eq!(
            e.offset,
            Vec2::new(0.0, -8.0),
            "an exit that rises ends above"
        );

        let (e, _) = effect("scale blur:3", false);
        assert_eq!(e.scale, 0.95);
        assert_eq!(e.blur, 3.0);
    }

    #[test]
    fn spring_times_a_side() {
        let (_, spring) = effect("fade spring:0.25:0.2", false);
        assert_eq!(spring, Some(Spring::new(0.25, 0.2)));
        let (_, spring) = effect("fade spring:0.4", true);
        assert_eq!(spring, Some(Spring::new(0.4, 0.0)));
    }

    #[test]
    fn none_alone_and_bad_strings() {
        assert_eq!(parse_presence("none", false), Ok(Presence::None));
        for bad in [
            "",
            "wobble",
            "fade none",
            "scale:0",
            "spring:0",
            "spring:1:2",
            "fade:x",
        ] {
            assert!(parse_presence(bad, false).is_err(), "{bad:?} parsed");
        }
    }
}
