//! The applet table. One module per applet; adding one is one line here.

mod args;
pub(crate) mod atom_split;
mod catalyst;
mod catalyst_conf;
mod catalyst_finish;
mod catalyst_keys;
mod catalyst_plan;
mod catalyst_prepare;
mod catalyst_run;
mod catalyst_setup;
mod catalyst_snapshot;
mod catalyst_spec;
mod cfgprotect;
mod common;
mod crossdev;
mod deps;
mod dispatch_conf;
mod eclean;
mod eclean_exclude;
mod eclean_keep;
mod eix;
mod eix_update;
pub(crate) mod eixdb;
mod eixprofile;
mod eixsource;
mod eixview;
mod elog;
mod elogv;
mod emaint;
pub(crate) mod emergelog;
mod emirrordist;
mod enalyze;
mod env_update;
mod epkginfo;
mod equery;
mod eread;
mod eshowkw;
mod etc_update;
mod euse;
mod format;
mod freeze;
mod gemato;
mod genlop;
mod imlate;
mod mirrorselect;
mod overlay_prune;
pub(crate) mod pkgmatch;
mod profile;
mod qatom;
mod qcheck;
mod qdepends;
mod qfile;
mod qgrep;
mod qkeyword;
mod qlist;
mod qlop;
mod qmanifest;
mod qpkg;
mod qsearch;
mod qsize;
mod qtbz2;
mod qtegrity;
mod quickpkg;
mod quse;
mod qwhich;
mod qxpak;
mod revdep_rebuild;
pub(crate) mod treekw;
pub(crate) mod useflags;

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
        name: "etc-update",
        run: etc_update::run,
    },
    Applet {
        name: "dispatch-conf",
        run: dispatch_conf::run,
    },
    Applet {
        name: "eclean-dist",
        run: eclean::run_dist,
    },
    Applet {
        name: "eclean-pkg",
        run: eclean::run_pkg,
    },
    Applet {
        name: "profile",
        run: profile::run,
    },
    Applet {
        name: "eread",
        run: eread::run,
    },
    Applet {
        name: "elogv",
        run: elogv::run,
    },
    Applet {
        name: "revdep-rebuild",
        run: revdep_rebuild::run,
    },
    Applet {
        name: "env-update",
        run: env_update::run,
    },
    Applet {
        name: "catalyst",
        run: catalyst::run,
    },
    Applet {
        name: "crossdev",
        run: crossdev::run,
    },
    Applet {
        name: "mirrorselect",
        run: mirrorselect::run,
    },
    Applet {
        name: "emaint",
        run: emaint::run,
    },
    Applet {
        name: "emirrordist",
        run: emirrordist::run,
    },
    Applet {
        name: "gemato",
        run: gemato::run,
    },
    Applet {
        name: "qtegrity",
        run: qtegrity::run,
    },
    Applet {
        name: "qmanifest",
        run: qmanifest::run,
    },
    Applet {
        name: "qtbz2",
        run: qtbz2::run,
    },
    Applet {
        name: "qxpak",
        run: qxpak::run,
    },
    Applet {
        name: "qpkg",
        run: qpkg::run,
    },
    Applet {
        name: "quickpkg",
        run: quickpkg::run,
    },
    Applet {
        name: "overlay-prune",
        run: overlay_prune::run,
    },
    Applet {
        name: "freeze",
        run: freeze::run,
    },
    Applet {
        name: "enalyze",
        run: enalyze::run,
    },
    Applet {
        name: "eix-update",
        run: eix_update::run,
    },
    Applet {
        name: "eix",
        run: eix::run,
    },
    Applet {
        name: "euse",
        run: euse::run,
    },
    Applet {
        name: "epkginfo",
        run: epkginfo::run,
    },
    Applet {
        name: "imlate",
        run: imlate::run,
    },
    Applet {
        name: "eshowkw",
        run: eshowkw::run,
    },
    Applet {
        name: "qkeyword",
        run: qkeyword::run,
    },
    Applet {
        name: "qsearch",
        run: qsearch::run,
    },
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
