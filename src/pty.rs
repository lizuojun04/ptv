use ratatui::prelude::*;
use rustix::{
    fs::{self, OFlags},
    process,
    pty::{self, OpenptFlags},
    termios::{Winsize, tcsetwinsize},
};
use std::{
    fs::File,
    io,
    os::{
        fd::{BorrowedFd, OwnedFd},
        unix::process::CommandExt,
    },
    process::Command,
};

pub fn open(w: u16, h: u16) -> io::Result<(File, OwnedFd)> {
    let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
    let tty = File::from(pty::openpt(flags)?);
    pty::grantpt(&tty)?;
    pty::unlockpt(&tty)?;
    let slave = pty::ioctl_tiocgptpeer(&tty, flags)?;
    tcsetwinsize(&tty, size(w, h))?;
    fs::fcntl_setfl(&tty, OFlags::NONBLOCK)?;
    Ok((tty, slave))
}
pub fn resize(tty: &File, w: u16, h: u16) -> io::Result<()> {
    tcsetwinsize(tty, size(w, h))?;
    Ok(())
}
fn size(w: u16, h: u16) -> Winsize {
    Winsize {
        ws_row: h,
        ws_col: w,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

pub fn control(command: &mut Command, fd: i32) {
    // After stdio duplication the chosen descriptor is the slave, not ptv's tty.
    unsafe {
        command.pre_exec(move || {
            process::setsid()?;
            process::ioctl_tiocsctty(BorrowedFd::borrow_raw(fd))?;
            Ok(())
        });
    }
}

pub fn draw(screen: &vt100::Screen, buf: &mut Buffer, r: Rect) {
    for y in 0..r.height {
        for x in 0..r.width {
            let Some(cell) = screen.cell(y, x) else {
                continue;
            };
            let dest = &mut buf[(r.x + x, r.y + y)];
            if cell.has_contents() {
                dest.set_symbol(&cell.contents());
            }
            dest.set_fg(color(cell.fgcolor()))
                .set_bg(color(cell.bgcolor()));
            for (on, m) in [
                (cell.bold(), Modifier::BOLD),
                (cell.italic(), Modifier::ITALIC),
                (cell.underline(), Modifier::UNDERLINED),
                (cell.inverse(), Modifier::REVERSED),
            ] {
                if on {
                    dest.modifier.insert(m);
                }
            }
        }
    }
}
fn color(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}
