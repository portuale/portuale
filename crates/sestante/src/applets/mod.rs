//! The applet table. One module per applet; adding one is one line here.

mod args;
mod atom_split;
mod deps;
pub(crate) mod emergelog;
mod equery;
mod format;
mod genlop;
pub(crate) mod pkgmatch;
mod qatom;
mod qcheck;
mod qdepends;
mod qfile;
mod qgrep;
mod qlist;
mod qlop;
mod qsize;
mod quse;
mod qwhich;

use crate::common::Common;

/// One applet: the name it is called by and its entry point.
pub struct Applet {
    pub name: &'static str,
    run: fn(&Common, &[String], &mut dyn std::io::Write, &mut dyn std::io::Write) -> u8,
}

impl Applet {
    /// Runs the applet with the shared options already taken off `args`.
    pub fn run(
        &self,
        common: &Common,
        args: &[String],
        out: &mut dyn std::io::Write,
        err: &mut dyn std::io::Write,
    ) -> u8 {
        (self.run)(common, args, out, err)
    }
}

static APPLETS: &[Applet] = &[
    Applet {
        name: "equery",
        run: equery::run,
    },
    Applet {
        name: "genlop",
        run: genlop::run,
    },
    Applet {
        name: "qatom",
        run: qatom::run,
    },
    Applet {
        name: "qcheck",
        run: qcheck::run,
    },
    Applet {
        name: "qdepends",
        run: qdepends::run,
    },
    Applet {
        name: "qfile",
        run: qfile::run,
    },
    Applet {
        name: "qgrep",
        run: qgrep::run,
    },
    Applet {
        name: "qlist",
        run: qlist::run,
    },
    Applet {
        name: "qlop",
        run: qlop::run,
    },
    Applet {
        name: "qsize",
        run: qsize::run,
    },
    Applet {
        name: "quse",
        run: quse::run,
    },
    Applet {
        name: "qwhich",
        run: qwhich::run,
    },
];

/// The applet called `name`.
pub fn find(name: &str) -> Option<&'static Applet> {
    APPLETS.iter().find(|a| a.name == name)
}

/// The usage text of the multicall front-end.
pub fn usage() -> String {
    let names: Vec<&str> = APPLETS.iter().map(|a| a.name).collect();
    format!(
        "usage: sestante [--vdb=files|sqlite:PATH|redb:PATH] [--host=NAME] [--json] [--root=PATH] \
         <applet> [args]\napplets: {}",
        names.join(" ")
    )
}
