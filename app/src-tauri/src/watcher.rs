//! Watches this computer's library while the app runs and tells the window (event
//! `library-changed`) when notes change on disk: here, in the Explorer, or on another computer
//! through Nextcloud. The watcher follows the library chosen in the settings, and starts again when
//! the library's folder went away (a drive unplugged, a network share that dropped) and came back.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use ardoise_core::library::{Library, LibraryChange, LibraryError, LibraryWatcher};
use tauri::{AppHandle, Emitter, Manager};

/// Event sent to the main window; its payload is the list of changes.
pub const LIBRARY_CHANGED: &str = "library-changed";

/// Quiet period before a batch of changes is reported.
pub const DEBOUNCE: Duration = Duration::from_millis(300);

/// How often the watch is looked after: the folder it was started on is still there (two questions
/// about the folder itself, nothing is listed), or a library that could not be opened (a network
/// drive or a disk mounted after the start) is tried again.
const LOOK_EVERY: Duration = Duration::from_secs(5);

struct Running {
    folder: Arc<Folder>,
    _watcher: LibraryWatcher,
}

/// The folder a watch was started on. The system ends a watch for good, without a word, when its
/// folder goes away, even if it is back a moment later: [`Folder::is_still_there`] tells.
struct Folder {
    root: PathBuf,
    /// Open on the folder: on a network share that dropped, it fails even once the share is back. None on
    /// a file system that never answers about an open folder.
    handle: Option<File>,
    /// Tells a folder made again under the same name from the one that was watched.
    created: Option<SystemTime>,
}

impl Folder {
    fn of(root: &Path) -> Self {
        Self::with(root, open_folder(root))
    }

    fn with(root: &Path, handle: Option<File>) -> Self {
        Folder {
            root: root.to_path_buf(),
            handle: handle.filter(|handle| handle.metadata().is_ok()),
            created: created(root),
        }
    }

    fn is_still_there(&self) -> bool {
        self.root.is_dir()
            && created(&self.root) == self.created
            && self
                .handle
                .as_ref()
                .is_none_or(|handle| handle.metadata().is_ok())
    }
}

fn created(folder: &Path) -> Option<SystemTime> {
    fs::metadata(folder).ok()?.created().ok()
}

/// A handle that only reads the folder's attributes and lets anyone rename or delete it.
fn open_folder(folder: &Path) -> Option<File> {
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_READ_ATTRIBUTES: u32 = 0x80;
        /// Windows opens a folder only with this flag.
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        options
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    #[cfg(not(windows))]
    options.read(true);
    options.open(folder).ok()
}

/// What [`LibraryWatch::look_once`] found or did.
#[derive(Debug, PartialEq, Eq)]
enum Look {
    /// The library is watched, nothing to do.
    Watching,
    /// The library cannot be watched for now.
    Again,
    /// Watching started.
    Started,
    /// Another library was chosen meanwhile.
    Superseded,
}

/// The running watcher, if any (managed state).
#[derive(Default)]
pub struct LibraryWatch {
    current: Mutex<Option<Running>>,
    /// Counts the calls of [`follow`](Self::follow): a watch that is no longer the latest
    /// choice is not looked after any more.
    choice: AtomicU64,
}

impl LibraryWatch {
    /// Watches `library` (none: stops watching), sending changes to the main window. A failure
    /// is logged and leaves the app without live refresh, never stops it. The watch is then looked
    /// after every few seconds: the refresh starts when the folder of the library comes, and starts
    /// again when it went away and came back.
    pub fn follow(&self, app: &AppHandle, library: Option<&str>) {
        let choice = self.choice.fetch_add(1, Ordering::SeqCst) + 1;
        // The handwriting index follows the library, and every change in it.
        crate::handwriting::refresh(app);
        let result = self.follow_with(library.map(Path::new), changes_to_window(app));
        if let Err(error) = result {
            eprintln!("Ardoise: {error}");
        }
        if let Some(root) = library {
            look_after(app.clone(), PathBuf::from(root), choice);
        }
    }

    /// One look at the watch of `root`, unless another library was chosen since (`choice` is no
    /// longer the latest): starts it if it could not start before, or if the folder it was started
    /// on went away.
    fn look_once(
        &self,
        root: &Path,
        choice: u64,
        on_change: impl FnMut(Vec<LibraryChange>) + Send + 'static,
    ) -> Look {
        let folder = self
            .running()
            .as_ref()
            .map(|running| Arc::clone(&running.folder));
        // Without the lock: a network share that does not answer takes its time.
        let watching = folder.is_some_and(|folder| folder.is_still_there());
        let mut current = self.running();
        // Checked under the lock: a newer `follow` that waits for it replaces what is set here.
        if self.choice.load(Ordering::SeqCst) != choice {
            return Look::Superseded;
        }
        if watching {
            return Look::Watching;
        }
        *current = None;
        match start(root, on_change) {
            Ok(running) => {
                *current = Some(running);
                Look::Started
            }
            Err(_) => Look::Again,
        }
    }

    fn running(&self) -> std::sync::MutexGuard<'_, Option<Running>> {
        self.current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// [`follow`](Self::follow) with any receiver of the changes. Nothing happens when the
    /// library is the one already watched.
    pub fn follow_with(
        &self,
        library: Option<&Path>,
        on_change: impl FnMut(Vec<LibraryChange>) + Send + 'static,
    ) -> Result<(), LibraryError> {
        let mut current = self.running();
        if current.as_ref().map(|r| r.folder.root.as_path()) == library {
            return Ok(());
        }
        // The old watcher stops before the new one starts.
        *current = None;
        if let Some(root) = library {
            *current = Some(start(root, on_change)?);
        }
        Ok(())
    }

    /// Waits for the watcher's first scan (it runs on the watcher's thread): a note written
    /// before it ends is part of the starting state, not a change.
    #[cfg(test)]
    fn wait_until_scanned(&self) {
        if let Some(running) = self.running().as_ref() {
            running._watcher.wait_until_scanned();
        }
    }

    /// The library being watched.
    #[cfg(test)]
    fn watched(&self) -> Option<PathBuf> {
        self.running().as_ref().map(|r| r.folder.root.clone())
    }
}

/// Starts watching the library in `root`.
fn start(
    root: &Path,
    on_change: impl FnMut(Vec<LibraryChange>) + Send + 'static,
) -> Result<Running, LibraryError> {
    let library = Library::open(root)?;
    // The folder first: one that goes away while the watch starts is then noticed.
    let folder = Arc::new(Folder::of(root));
    let watcher = library.watch(DEBOUNCE, on_change)?;
    Ok(Running {
        folder,
        _watcher: watcher,
    })
}

/// What the watcher does with a batch of changes: tells the main window and the handwriting
/// index.
fn changes_to_window(app: &AppHandle) -> impl FnMut(Vec<LibraryChange>) + Send + 'static + use<> {
    let app = app.clone();
    move |changes| {
        let _ = app.emit_to("main", LIBRARY_CHANGED, changes);
        crate::handwriting::refresh(&app);
    }
}

/// Looks after the watch of `root` every [`LOOK_EVERY`], until another library is chosen. When it
/// starts, the window is told to list the library again: it may have changed (or been unreadable)
/// while nothing was watching.
fn look_after(app: AppHandle, root: PathBuf, choice: u64) {
    let _ = std::thread::Builder::new()
        .name("ardoise-library-watch-look".into())
        .spawn(move || {
            loop {
                std::thread::sleep(LOOK_EVERY);
                let watch = app.state::<LibraryWatch>();
                match watch.look_once(&root, choice, changes_to_window(&app)) {
                    Look::Watching | Look::Again => {}
                    Look::Superseded => return,
                    Look::Started => {
                        let _ = app.emit_to("main", LIBRARY_CHANGED, Vec::<LibraryChange>::new());
                        crate::handwriting::refresh(&app);
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::library::tests::{library, write_sample};

    #[test]
    fn reports_changes_and_follows_the_chosen_library() {
        let (dir, library) = library();
        let watch = LibraryWatch::default();
        let (sender, receiver) = mpsc::channel();
        watch
            .follow_with(Some(dir.path()), move |changes| {
                let _ = sender.send(changes);
            })
            .unwrap();
        assert_eq!(watch.watched().as_deref(), Some(dir.path()));
        watch.wait_until_scanned();

        let saved = write_sample(&library, "", "Essai");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut seen = false;
        while !seen && std::time::Instant::now() < deadline {
            if let Ok(changes) = receiver.recv_timeout(Duration::from_millis(200)) {
                seen = changes.iter().any(|c| c.path() == saved.path);
            }
        }
        assert!(seen, "the new note was reported");

        // Another library: the first one is no longer watched.
        let (other, _) = crate::library::tests::library();
        watch.follow_with(Some(other.path()), |_| {}).unwrap();
        assert_eq!(watch.watched().as_deref(), Some(other.path()));
        // Not a library: logged by `follow`, never a panic; nothing is watched.
        let plain = tempfile::tempdir().unwrap();
        let error = watch.follow_with(Some(plain.path()), |_| {}).unwrap_err();
        assert_eq!(error.code(), "notALibrary");
        assert_eq!(watch.watched(), None);
        watch.follow_with(None, |_| {}).unwrap();
        assert_eq!(watch.watched(), None);
    }

    #[test]
    fn a_library_that_comes_after_the_start_is_watched() {
        // A drive mounted after the start: the folder is not a library yet.
        let drive = tempfile::tempdir().unwrap();
        let watch = LibraryWatch::default();
        let first = watch.choice.fetch_add(1, Ordering::SeqCst) + 1;
        assert!(
            watch
                .follow_with(Some(drive.path()), |_| {})
                .is_err_and(|error| error.code() == "notALibrary")
        );
        assert_eq!(watch.look_once(drive.path(), first, |_| {}), Look::Again);
        assert_eq!(watch.watched(), None);

        // The library appears: the next try starts the watch.
        std::fs::create_dir(drive.path().join("_ardoise")).unwrap();
        assert_eq!(watch.look_once(drive.path(), first, |_| {}), Look::Started);
        assert_eq!(watch.watched().as_deref(), Some(drive.path()));

        // A retry of an older choice does not replace the newer one.
        let (other, _) = crate::library::tests::library();
        let second = watch.choice.fetch_add(1, Ordering::SeqCst) + 1;
        watch.follow_with(Some(other.path()), |_| {}).unwrap();
        assert_eq!(
            watch.look_once(drive.path(), first, |_| {}),
            Look::Superseded
        );
        assert_eq!(watch.watched().as_deref(), Some(other.path()));
        assert_ne!(first, second);
    }

    /// Some file systems (WebDAV, virtual drives) never say anything about an open folder: that is no
    /// sign that it went away. The `NUL` device answers the same way.
    #[cfg(windows)]
    #[test]
    fn a_folder_whose_handle_never_answers_is_still_there() {
        let (dir, _) = library();
        let mute = File::open("NUL").unwrap();
        assert!(mute.metadata().is_err());
        assert!(Folder::with(dir.path(), Some(mute)).is_still_there());
    }

    /// A library in a folder of its own, that a test can take away.
    fn removable_library() -> (tempfile::TempDir, PathBuf) {
        let drive = tempfile::tempdir().unwrap();
        let root = drive.path().join("Notes");
        std::fs::create_dir_all(root.join("_ardoise")).unwrap();
        (drive, root)
    }

    /// Whether a note written now in `root` is reported.
    fn reports_a_new_note(
        root: &Path,
        title: &str,
        receiver: &mpsc::Receiver<Vec<LibraryChange>>,
    ) -> bool {
        let saved = write_sample(&Library::open(root).unwrap(), "", title);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Ok(changes) = receiver.recv_timeout(Duration::from_millis(200))
                && changes.iter().any(|c| c.path() == saved.path)
            {
                return true;
            }
        }
        false
    }

    #[test]
    fn a_library_that_goes_away_and_comes_back_is_watched_again() {
        let (_drive, root) = removable_library();
        let watch = LibraryWatch::default();
        let choice = watch.choice.fetch_add(1, Ordering::SeqCst) + 1;
        let (sender, receiver) = mpsc::channel();
        let report = move || {
            let sender = sender.clone();
            move |changes| {
                let _ = sender.send(changes);
            }
        };
        watch.follow_with(Some(&root), report()).unwrap();
        watch.wait_until_scanned();
        assert!(reports_a_new_note(&root, "Avant", &receiver));
        assert_eq!(watch.look_once(&root, choice, report()), Look::Watching);

        // The drive goes: nothing to watch until it is back.
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(watch.look_once(&root, choice, report()), Look::Again);
        assert_eq!(watch.watched(), None);
        assert_eq!(watch.look_once(&root, choice, report()), Look::Again);
        std::fs::create_dir_all(root.join("_ardoise")).unwrap();
        assert_eq!(watch.look_once(&root, choice, report()), Look::Started);
        watch.wait_until_scanned();
        assert!(reports_a_new_note(&root, "Après", &receiver));
        assert_eq!(watch.look_once(&root, choice, report()), Look::Watching);
    }

    #[test]
    fn a_library_back_before_the_next_look_is_watched_again() {
        let (_drive, root) = removable_library();
        let watch = LibraryWatch::default();
        let choice = watch.choice.fetch_add(1, Ordering::SeqCst) + 1;
        let (sender, receiver) = mpsc::channel();
        watch.follow_with(Some(&root), |_| {}).unwrap();
        watch.wait_until_scanned();
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::create_dir_all(root.join("_ardoise")).unwrap();

        // Following the same library again does not start the ended watch: the next look does.
        watch.follow_with(Some(&root), |_| {}).unwrap();
        let started = watch.look_once(&root, choice, move |changes| {
            let _ = sender.send(changes);
        });
        assert_eq!(started, Look::Started);
        watch.wait_until_scanned();
        assert!(reports_a_new_note(&root, "Après", &receiver));
    }

    #[test]
    fn a_renamed_library_folder_is_not_the_library_any_more() {
        let (drive, root) = removable_library();
        let watch = LibraryWatch::default();
        let choice = watch.choice.fetch_add(1, Ordering::SeqCst) + 1;
        watch.follow_with(Some(&root), |_| {}).unwrap();
        watch.wait_until_scanned();
        let away = drive.path().join("Ailleurs");
        // The open handle and the watch leave the folder free to be renamed.
        std::fs::rename(&root, &away).unwrap();
        assert_eq!(watch.look_once(&root, choice, |_| {}), Look::Again);
        std::fs::rename(&away, &root).unwrap();
        assert_eq!(watch.look_once(&root, choice, |_| {}), Look::Started);
    }
}
