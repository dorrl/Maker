use resvg::tiny_skia;
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{OsStr, OsString, c_void},
    io,
    mem::{size_of, zeroed},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};

pub type Handle = isize;
pub type Proc = extern "system" fn(Handle, u32, usize, isize) -> isize;

pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SETTEXT: u32 = 0x000c;
pub const WM_NCDESTROY: u32 = 0x0082;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SHOWWINDOW: u32 = 0x0018;
pub const WM_DRAWITEM: u32 = 0x002b;
pub const WM_NOTIFY: u32 = 0x004e;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_CTLCOLOREDIT: u32 = 0x0133;
pub const WM_CTLCOLORLISTBOX: u32 = 0x0134;
pub const WM_CTLCOLORBTN: u32 = 0x0135;
pub const WM_CTLCOLORSTATIC: u32 = 0x0138;
pub const WM_DROPFILES: u32 = 0x0233;
pub const WM_ENTERSIZEMOVE: u32 = 0x0231;
pub const WM_EXITSIZEMOVE: u32 = 0x0232;
pub const WM_SETTINGCHANGE: u32 = 0x001a;
pub const WM_DPICHANGED: u32 = 0x02e0;
pub const WM_PAINT: u32 = 0x000f;
pub const WM_PRINTCLIENT: u32 = 0x0318;
pub const WM_NCPAINT: u32 = 0x0085;
pub const WM_NCMOUSEMOVE: u32 = 0x00a0;
pub const WM_NCLBUTTONDOWN: u32 = 0x00a1;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_CONTEXTMENU: u32 = 0x007b;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_SYSKEYUP: u32 = 0x0105;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MOUSEWHEEL: u32 = 0x020a;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_MOUSELEAVE: u32 = 0x02a3;
pub const WM_VSCROLL: u32 = 0x0115;
pub const WM_HSCROLL: u32 = 0x0114;

pub const WS_CHILD: u32 = 0x40000000;
pub const WS_TABSTOP: u32 = 0x00010000;
pub const WS_VSCROLL: u32 = 0x00200000;
pub const WS_HSCROLL: u32 = 0x00100000;
pub const WS_BORDER: u32 = 0x00800000;
pub const ES_MULTILINE: u32 = 0x0004;
pub const ES_AUTOHSCROLL: u32 = 0x0080;
pub const ES_AUTOVSCROLL: u32 = 0x0040;
pub const ES_NOHIDESEL: u32 = 0x0100;
pub const ES_WANTRETURN: u32 = 0x1000;
pub const ES_DISABLENOSCROLL: u32 = 0x2000;
pub const BS_OWNERDRAW: u32 = 0x000b;
pub const BS_NOTIFY: u32 = 0x4000;
pub const BM_GETSTATE: u32 = 0x00f2;
pub const LBS_NOTIFY: u32 = 0x0001;
pub const LBS_OWNERDRAWFIXED: u32 = 0x0010;
pub const LBS_HASSTRINGS: u32 = 0x0040;
pub const LBS_EXTENDEDSEL: u32 = 0x0800;
pub const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;
pub const LBS_DISABLENOSCROLL: u32 = 0x1000;
pub const SS_CENTERIMAGE: u32 = 0x0200;
pub const SS_NOPREFIX: u32 = 0x0080;
pub const SS_OWNERDRAW: u32 = 0x000d;
pub const SS_NOTIFY: u32 = 0x0100;

pub const EM_SETMODIFY: u32 = 0x00b9;
pub const EM_GETMODIFY: u32 = 0x00b8;
pub const EM_SCROLLCARET: u32 = 0x00b7;
pub const EM_SCROLL: u32 = 0x00b5;
pub const EM_LINESCROLL: u32 = 0x00b6;
pub const EM_GETRECT: u32 = 0x00b2;
pub const EM_GETLINECOUNT: u32 = 0x00ba;
pub const EM_LINEINDEX: u32 = 0x00bb;
pub const EM_GETFIRSTVISIBLELINE: u32 = 0x00ce;
pub const EM_POSFROMCHAR: u32 = 0x00d6;
pub const EM_SETMARGINS: u32 = 0x00d3;
pub const EM_EXLINEFROMCHAR: u32 = 0x0400 + 54;
pub const EM_EMPTYUNDOBUFFER: u32 = 0x00cd;
pub const EM_CANUNDO: u32 = 0x00c6;
pub const EM_CANREDO: u32 = 0x0400 + 85;
pub const EM_REDO: u32 = 0x0400 + 84;
pub const EM_UNDO: u32 = 0x00c7;
pub const EM_EXLIMITTEXT: u32 = 0x0400 + 53;
pub const EM_SETEVENTMASK: u32 = 0x0400 + 69;
pub const EM_GETEVENTMASK: u32 = 0x0400 + 59;
pub const EM_SETBKGNDCOLOR: u32 = 0x0400 + 67;
pub const EM_SETTARGETDEVICE: u32 = 0x0400 + 72;
pub const EM_SETUNDOLIMIT: u32 = 0x0400 + 82;
pub const EM_STOPGROUPTYPING: u32 = 0x0400 + 88;
pub const EM_GETSCROLLPOS: u32 = 0x0400 + 221;
pub const EM_SETSCROLLPOS: u32 = 0x0400 + 222;
pub const EN_CHANGE: u16 = 0x0300;
pub const EN_SETFOCUS: u16 = 0x0100;
pub const EN_HSCROLL: u16 = 0x0601;
pub const EN_VSCROLL: u16 = 0x0602;
pub const EN_SELCHANGE: u32 = 0x0702;
pub const ENM_CHANGE: isize = 1;
pub const ENM_SCROLL: isize = 4;
pub const ENM_SELCHANGE: isize = 0x00080000;
pub const LB_RESETCONTENT: u32 = 0x0184;
pub const LB_ADDSTRING: u32 = 0x0180;
const LB_INSERTSTRING: u32 = 0x0181;
pub const LB_DELETESTRING: u32 = 0x0182;
pub const LB_GETCOUNT: u32 = 0x018b;
pub const LB_GETTOPINDEX: u32 = 0x018e;
pub const LB_SETTOPINDEX: u32 = 0x0197;
pub const LB_SETITEMHEIGHT: u32 = 0x01a0;
pub const LB_GETITEMHEIGHT: u32 = 0x01a1;
pub const LB_SETITEMDATA: u32 = 0x019a;
pub const LB_GETITEMDATA: u32 = 0x0199;
pub const LB_SETSEL: u32 = 0x0185;
const LB_GETSELCOUNT: u32 = 0x0190;
const LB_GETSELITEMS: u32 = 0x0191;
const LB_SETCARETINDEX: u32 = 0x019e;
const LB_GETCARETINDEX: u32 = 0x019f;
pub const MB_ICONERROR: u32 = 0x10;
pub const MB_YESNOCANCEL: u32 = 3;
pub const MB_ICONWARNING: u32 = 0x30;
pub const MB_OKCANCEL: u32 = 1;
pub const EM_SETREADONLY: u32 = 0x00cf;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_NOCOPYBITS: u32 = 0x0100;
const SWP_DEFERERASE: u32 = 0x2000;
const SWP_NOSIZE: u32 = 1;
const SWP_NOMOVE: u32 = 2;
const SWP_NOZORDER: u32 = 4;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SWP_HIDEWINDOW: u32 = 0x0080;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy)]
pub struct SavedWindow {
    pub normal: Rect,
    pub maximized: bool,
}

#[repr(C)]
struct WindowPlacement {
    length: u32,
    flags: u32,
    show: u32,
    min: Point,
    max: Point,
    normal: Rect,
}

#[repr(C)]
pub struct Msg {
    pub window: Handle,
    pub message: u32,
    pub wparam: usize,
    pub lparam: isize,
    time: u32,
    pub point: Point,
    private: u32,
}

#[repr(C)]
struct WindowClass {
    size: u32,
    style: u32,
    proc: Option<Proc>,
    class_extra: i32,
    window_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu: *const u16,
    name: *const u16,
    icon_small: Handle,
}

#[repr(C)]
pub struct Notify {
    pub window: Handle,
    pub id: usize,
    pub code: u32,
}

#[repr(C)]
struct ToolInfo {
    size: u32,
    flags: u32,
    owner: Handle,
    tool: usize,
    rect: Rect,
    instance: Handle,
    text: *const u16,
    data: isize,
}

#[repr(C)]
pub struct DrawItem {
    pub kind: u32,
    pub id: u32,
    pub item: u32,
    pub action: u32,
    pub state: u32,
    pub window: Handle,
    pub dc: Handle,
    pub rect: Rect,
    pub data: usize,
}

#[repr(C)]
struct OpenFile {
    size: u32,
    owner: Handle,
    instance: Handle,
    filter: *const u16,
    custom_filter: *mut u16,
    max_custom: u32,
    filter_index: u32,
    file: *mut u16,
    max_file: u32,
    file_title: *mut u16,
    max_title: u32,
    initial_dir: *const u16,
    title: *const u16,
    flags: u32,
    file_offset: u16,
    extension: u16,
    default_extension: *const u16,
    param: isize,
    hook: usize,
    template: *const u16,
    reserved: *mut c_void,
    reserved_size: u32,
    flags_ex: u32,
}

#[repr(C)]
struct InitControls {
    size: u32,
    classes: u32,
}

#[repr(C)]
#[derive(Debug, Default, Copy, Clone, Eq, PartialEq)]
pub struct Selection {
    pub start: i32,
    pub end: i32,
}

#[repr(C)]
struct TextLength {
    flags: u32,
    codepage: u32,
}

#[repr(C)]
struct GetText {
    bytes: u32,
    flags: u32,
    codepage: u32,
    default: *const u8,
    used: *mut i32,
}

#[repr(C)]
struct CharFormat {
    size: u32,
    mask: u32,
    effects: u32,
    height: i32,
    offset: i32,
    color: u32,
    charset: u8,
    family: u8,
    face: [u16; 32],
    weight: u16,
    spacing: i16,
    background: u32,
    locale: u32,
    cookie: u32,
    style: i16,
    kerning: u16,
    underline_type: u8,
    animation: u8,
    revision_author: u8,
    underline_color: u8,
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

#[repr(C)]
struct TextDocumentVtable {
    query: unsafe extern "system" fn(*mut TextDocument, *const Guid, *mut *mut TextDocument) -> i32,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut TextDocument) -> u32,
    before_default_tab_stop: [usize; 11],
    set_default_tab_stop: unsafe extern "system" fn(*mut TextDocument, f32) -> i32,
    before_freeze: [usize; 3],
    freeze: unsafe extern "system" fn(*mut TextDocument, *mut i32) -> i32,
    unfreeze: unsafe extern "system" fn(*mut TextDocument, *mut i32) -> i32,
    before_undo: [usize; 2],
    undo: unsafe extern "system" fn(*mut TextDocument, i32, *mut i32) -> i32,
    redo: usize,
    range: unsafe extern "system" fn(*mut TextDocument, i32, i32, *mut *mut TomRange) -> i32,
}

#[repr(C)]
struct TomRange {
    vtable: *const TomRangeVtable,
}

#[repr(C)]
struct TomRangeVtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut TomRange) -> u32,
    before_start: [usize; 11],
    get_start: unsafe extern "system" fn(*mut TomRange, *mut i32) -> i32,
    set_start: usize,
    get_end: unsafe extern "system" fn(*mut TomRange, *mut i32) -> i32,
    set_end: usize,
    get_font: unsafe extern "system" fn(*mut TomRange, *mut *mut TomFont) -> i32,
    set_font: usize,
    get_para: unsafe extern "system" fn(*mut TomRange, *mut *mut TomPara) -> i32,
    before_index: [usize; 5],
    get_index: unsafe extern "system" fn(*mut TomRange, i32, *mut i32) -> i32,
    set_index: unsafe extern "system" fn(*mut TomRange, i32, i32, i32) -> i32,
    set_range: unsafe extern "system" fn(*mut TomRange, i32, i32) -> i32,
}

#[repr(C)]
struct TomFont {
    vtable: *const TomFontVtable,
}

#[repr(C)]
struct TomFontVtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut TomFont) -> u32,
    before_background: [usize; 16],
    set_background: unsafe extern "system" fn(*mut TomFont, i32) -> i32,
    before_foreground: [usize; 5],
    set_foreground: unsafe extern "system" fn(*mut TomFont, i32) -> i32,
    before_spacing: [usize; 25],
    set_spacing: unsafe extern "system" fn(*mut TomFont, f32) -> i32,
}

#[repr(C)]
struct TomPara {
    vtable: *const TomParaVtable,
}

#[repr(C)]
struct TomParaVtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut TomPara) -> u32,
    before_indents: [usize; 39],
    set_indents: unsafe extern "system" fn(*mut TomPara, f32, f32, f32) -> i32,
}

pub struct TextAnchor(*mut TomRange);

impl TextAnchor {
    pub fn bounds(&self) -> Option<Selection> {
        let mut bounds = Selection::default();
        unsafe {
            let vtable = &*(*self.0).vtable;
            ((vtable.get_start)(self.0, &mut bounds.start) >= 0
                && (vtable.get_end)(self.0, &mut bounds.end) >= 0)
                .then_some(bounds)
        }
    }
}

impl Drop for TextAnchor {
    fn drop(&mut self) {
        unsafe { ((*(*self.0).vtable).release)(self.0) };
    }
}

pub struct TextGap {
    range: TextAnchor,
    paragraph: bool,
}

impl TextGap {
    pub fn set(&self, points: f32) -> bool {
        if self.paragraph {
            return self.set_indents(points, 0.0);
        }
        unsafe {
            let range = &*(*self.range.0).vtable;
            let mut font = null_mut();
            if (range.get_font)(self.range.0, &mut font) < 0 || font.is_null() {
                return false;
            }
            let table = &*(*font).vtable;
            let applied = (table.set_spacing)(font, points) >= 0;
            (table.release)(font);
            applied
        }
    }

    pub fn set_indents(&self, first: f32, following: f32) -> bool {
        unsafe {
            let mut para = null_mut();
            if ((*(*self.range.0).vtable).get_para)(self.range.0, &mut para) < 0 || para.is_null() {
                return false;
            }
            let table = &*(*para).vtable;
            let applied = (table.set_indents)(para, first, following, 0.0) >= 0;
            (table.release)(para);
            applied
        }
    }
}

pub struct RangeColor {
    range: *mut TomRange,
    font: *mut TomFont,
}

impl RangeColor {
    pub fn set(&self, start: i32, end: i32, color: u32, background: Option<u32>) -> bool {
        unsafe {
            let font = &*(*self.font).vtable;
            ((*(*self.range).vtable).set_range)(self.range, start, end) >= 0
                && (font.set_foreground)(self.font, color as i32) >= 0
                && background
                    .is_none_or(|color| (font.set_background)(self.font, color as i32) >= 0)
        }
    }
}

impl Drop for RangeColor {
    fn drop(&mut self) {
        unsafe {
            ((*(*self.font).vtable).release)(self.font);
            ((*(*self.range).vtable).release)(self.range);
        }
    }
}

#[repr(C)]
struct UnknownVtable {
    query: unsafe extern "system" fn(*mut Unknown, *const Guid, *mut *mut c_void) -> i32,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut Unknown) -> u32,
}

#[repr(C)]
struct Unknown {
    vtable: *const UnknownVtable,
}

#[repr(C)]
struct TextServicesVtable {
    unknown: UnknownVtable,
    send_message: usize,
    draw: usize,
    horizontal_scroll: unsafe extern "system" fn(
        *mut TextServices,
        *mut i32,
        *mut i32,
        *mut i32,
        *mut i32,
        *mut i32,
    ) -> i32,
}

#[repr(C)]
struct TextServices {
    vtable: *const TextServicesVtable,
}

#[repr(C)]
struct FileDialogVtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut FileDialog) -> u32,
    show: unsafe extern "system" fn(*mut FileDialog, Handle) -> i32,
    before_options: [usize; 5],
    set_options: unsafe extern "system" fn(*mut FileDialog, u32) -> i32,
    get_options: unsafe extern "system" fn(*mut FileDialog, *mut u32) -> i32,
    set_default_folder: usize,
    set_folder: unsafe extern "system" fn(*mut FileDialog, *mut ShellItem) -> i32,
    before_title: [usize; 4],
    set_title: unsafe extern "system" fn(*mut FileDialog, *const u16) -> i32,
    before_result: [usize; 2],
    get_result: unsafe extern "system" fn(*mut FileDialog, *mut *mut ShellItem) -> i32,
}

#[repr(C)]
struct FileDialog {
    vtable: *const FileDialogVtable,
}

#[repr(C)]
struct ShellItemVtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut ShellItem) -> u32,
    bind: usize,
    parent: usize,
    display_name: unsafe extern "system" fn(*mut ShellItem, u32, *mut *mut u16) -> i32,
}

#[repr(C)]
struct ShellItem {
    vtable: *const ShellItemVtable,
}

#[repr(C)]
struct FileOperation {
    vtable: *const FileOperationVtable,
}

#[repr(C)]
struct FileOperationVtable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut FileOperation) -> u32,
    advise: usize,
    unadvise: usize,
    flags: unsafe extern "system" fn(*mut FileOperation, u32) -> i32,
    progress_message: usize,
    progress_dialog: usize,
    properties: usize,
    owner: unsafe extern "system" fn(*mut FileOperation, Handle) -> i32,
    before_copy: [usize; 6],
    copy: unsafe extern "system" fn(
        *mut FileOperation,
        *mut ShellItem,
        *mut ShellItem,
        *const u16,
        *mut c_void,
    ) -> i32,
    copy_items: usize,
    delete: unsafe extern "system" fn(*mut FileOperation, *mut ShellItem, *mut c_void) -> i32,
    delete_items: usize,
    new_item: usize,
    perform: unsafe extern "system" fn(*mut FileOperation) -> i32,
    aborted: unsafe extern "system" fn(*mut FileOperation, *mut i32) -> i32,
}

const SHELL_ITEM_IID: Guid = Guid(
    0x43826d1e,
    0xe718,
    0x42ee,
    [0xbc, 0x55, 0xa1, 0xe2, 0x61, 0xc3, 0x7b, 0xfe],
);

#[repr(C)]
struct TextDocument {
    vtable: *const TextDocumentVtable,
}

pub struct FormattingPause {
    document: *mut TextDocument,
    frozen: bool,
}

impl FormattingPause {
    pub fn set_tab_width(&self, points: f32) {
        unsafe { ((*(*self.document).vtable).set_default_tab_stop)(self.document, points) };
    }

    pub fn text_gap(&self, start: i32, end: i32, paragraph: bool) -> Option<TextGap> {
        let range = unsafe { anchored_range(self.document, start, end)? };
        Some(TextGap { range, paragraph })
    }

    pub fn range_color(&self) -> Option<RangeColor> {
        unsafe {
            let range = tom_range(self.document, 0)?;
            let mut font = null_mut();
            if ((*(*range).vtable).get_font)(range, &mut font) != 0 || font.is_null() {
                ((*(*range).vtable).release)(range);
                return None;
            }
            Some(RangeColor { range, font })
        }
    }
}

impl Drop for FormattingPause {
    fn drop(&mut self) {
        // ITextDocument::Undo(tomResume) resumes normal edit recording.
        unsafe {
            let table = &*(*self.document).vtable;
            (table.undo)(self.document, -9999994, null_mut());
            if self.frozen {
                (table.unfreeze)(self.document, &mut 0);
            }
            (table.release)(self.document);
        }
    }
}

#[repr(C)]
struct PaintStruct {
    dc: Handle,
    erase: i32,
    rect: Rect,
    restore: i32,
    update: i32,
    reserved: [u8; 32],
}

#[repr(C)]
pub struct ComboBoxInfo {
    size: u32,
    item: Rect,
    pub button: Rect,
    state: u32,
    combo: Handle,
    pub edit: Handle,
    pub list: Handle,
}

#[repr(C)]
struct LogFont {
    metrics: [i32; 5],
    italic: u8,
    underline: u8,
    strikeout: u8,
    charset: u8,
    quality: [u8; 4],
    face: [u16; 32],
}

#[repr(C)]
struct TrackMouse {
    size: u32,
    flags: u32,
    window: Handle,
    hover_time: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct ScrollInfo {
    size: u32,
    mask: u32,
    pub min: i32,
    pub max: i32,
    pub page: u32,
    pub position: i32,
    track: i32,
}

pub type SubclassProc = extern "system" fn(Handle, u32, usize, isize, usize, usize) -> isize;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, length: u32) -> u32;
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetLogicalDrives() -> u32;
    fn LoadLibraryW(name: *const u16) -> Handle;
    fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
    pub fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
    fn MoveFileW(source: *const u16, target: *const u16) -> i32;
    fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    fn GlobalLock(handle: Handle) -> *mut c_void;
    fn GlobalUnlock(handle: Handle) -> i32;
    fn GlobalSize(handle: Handle) -> usize;
    fn GlobalFree(handle: Handle) -> Handle;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(class: *const WindowClass) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        text: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        param: *const c_void,
    ) -> Handle;
    pub fn DefWindowProcW(window: Handle, message: u32, wp: usize, lp: isize) -> isize;
    pub fn DestroyWindow(window: Handle) -> i32;
    pub fn PostQuitMessage(exit: i32);
    pub fn GetMessageW(message: *mut Msg, window: Handle, min: u32, max: u32) -> i32;
    pub fn PeekMessageW(message: *mut Msg, window: Handle, min: u32, max: u32, remove: u32) -> i32;
    pub fn TranslateMessage(message: *const Msg) -> i32;
    pub fn DispatchMessageW(message: *const Msg) -> isize;
    fn SendMessageW(window: Handle, message: u32, wp: usize, lp: isize) -> isize;
    fn ShowWindow(window: Handle, show: i32) -> i32;
    fn SystemParametersInfoW(action: u32, parameter: u32, output: *mut c_void, flags: u32) -> i32;
    pub fn IsWindowVisible(window: Handle) -> i32;
    fn GetClientRect(window: Handle, rect: *mut Rect) -> i32;
    fn SetWindowTextW(window: Handle, value: *const u16) -> i32;
    fn GetWindowTextLengthW(window: Handle) -> i32;
    fn GetWindowTextW(window: Handle, text: *mut u16, max: i32) -> i32;
    fn WindowFromPoint(point: Point) -> Handle;
    fn GetAncestor(window: Handle, flags: u32) -> Handle;
    fn GetWindowLongW(window: Handle, index: i32) -> i32;
    fn SetWindowLongW(window: Handle, index: i32, value: i32) -> i32;
    fn MonitorFromWindow(window: Handle, flags: u32) -> Handle;
    fn GetMonitorInfoW(monitor: Handle, info: *mut MonitorInfo) -> i32;
    pub fn SetForegroundWindow(window: Handle) -> i32;
    pub fn SetFocus(window: Handle) -> Handle;
    pub fn GetFocus() -> Handle;
    fn GetDC(window: Handle) -> Handle;
    fn GetWindowDC(window: Handle) -> Handle;
    fn ReleaseDC(window: Handle, dc: Handle) -> i32;
    fn GetClipboardSequenceNumber() -> u32;
    fn OpenClipboard(window: Handle) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
    fn GetClipboardData(format: u32) -> Handle;
    fn SetClipboardData(format: u32, handle: Handle) -> Handle;
    fn GetNextDlgTabItem(window: Handle, control: Handle, previous: i32) -> Handle;
    pub fn GetDlgItem(window: Handle, id: i32) -> Handle;
    pub fn GetDlgCtrlID(window: Handle) -> i32;
    fn EnableWindow(window: Handle, enabled: i32) -> i32;
    pub fn IsWindowEnabled(window: Handle) -> i32;
    pub fn GetParent(window: Handle) -> Handle;
    pub fn SetParent(window: Handle, parent: Handle) -> Handle;
    pub fn SetCapture(window: Handle) -> Handle;
    pub fn GetCapture() -> Handle;
    pub fn ReleaseCapture() -> i32;
    pub fn GetForegroundWindow() -> Handle;
    pub fn GetSystemMetrics(index: i32) -> i32;
    pub fn PostMessageW(window: Handle, message: u32, wp: usize, lp: isize) -> i32;
    fn SetCursor(cursor: Handle) -> Handle;
    fn TrackMouseEvent(track: *const TrackMouse) -> i32;
    fn MapWindowPoints(from: Handle, to: Handle, points: *mut Point, count: u32) -> i32;
    fn BeginPaint(window: Handle, paint: *mut PaintStruct) -> Handle;
    fn EndPaint(window: Handle, paint: *const PaintStruct) -> i32;
    fn GetScrollInfo(window: Handle, axis: i32, info: *mut ScrollInfo) -> i32;
    fn SetScrollInfo(window: Handle, axis: i32, info: *const ScrollInfo, redraw: i32) -> i32;
    fn ShowScrollBar(window: Handle, axis: i32, show: i32) -> i32;
    pub fn GetDpiForWindow(window: Handle) -> u32;
    fn SetProcessDpiAwarenessContext(context: Handle) -> i32;
    fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    fn LoadIconW(instance: Handle, name: *const u16) -> Handle;
    fn GetWindowPlacement(window: Handle, placement: *mut WindowPlacement) -> i32;
    fn SetWindowPlacement(window: Handle, placement: *const WindowPlacement) -> i32;
    fn MessageBoxW(window: Handle, body: *const u16, title: *const u16, style: u32) -> i32;
    pub fn GetKeyState(key: i32) -> i16;
    pub fn GetAsyncKeyState(key: i32) -> i16;
    pub fn SetTimer(window: Handle, id: usize, ms: u32, callback: usize) -> usize;
    pub fn KillTimer(window: Handle, id: usize) -> i32;
    fn InvalidateRect(window: Handle, rect: *const Rect, erase: i32) -> i32;
    pub fn UpdateWindow(window: Handle) -> i32;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn DrawTextW(dc: Handle, text: *const u16, len: i32, rect: *mut Rect, format: u32) -> i32;
    fn GetWindowRect(window: Handle, rect: *mut Rect) -> i32;
    pub fn SetWindowPos(
        window: Handle,
        after: Handle,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    fn BeginDeferWindowPos(count: i32) -> Handle;
    fn DeferWindowPos(
        batch: Handle,
        window: Handle,
        after: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> Handle;
    fn EndDeferWindowPos(batch: Handle) -> i32;
    fn SetWindowRgn(window: Handle, region: Handle, redraw: i32) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateSolidBrush(color: u32) -> Handle;
    fn CreateCompatibleDC(dc: Handle) -> Handle;
    fn CreateCompatibleBitmap(dc: Handle, width: i32, height: i32) -> Handle;
    fn SaveDC(dc: Handle) -> i32;
    fn RestoreDC(dc: Handle, saved: i32) -> i32;
    fn IntersectClipRect(dc: Handle, left: i32, top: i32, right: i32, bottom: i32) -> i32;
    fn CreateDIBSection(
        dc: Handle,
        info: *const BitmapInfoHeader,
        usage: u32,
        pixels: *mut *mut c_void,
        section: Handle,
        offset: u32,
    ) -> Handle;
    fn SetViewportOrgEx(dc: Handle, x: i32, y: i32, previous: *mut Point) -> i32;
    fn DeleteDC(dc: Handle) -> i32;
    fn BitBlt(
        dst: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        src: Handle,
        sx: i32,
        sy: i32,
        op: u32,
    ) -> i32;
    fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> Handle;
    pub fn DeleteObject(object: Handle) -> i32;
    pub fn SetTextColor(dc: Handle, color: u32) -> u32;
    pub fn SetBkColor(dc: Handle, color: u32) -> u32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn GetTextExtentPoint32W(dc: Handle, text: *const u16, len: i32, size: *mut Point) -> i32;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        output: u32,
        clip: u32,
        quality: u32,
        family: u32,
        face: *const u16,
    ) -> Handle;
    fn EnumFontFamiliesExW(
        dc: Handle,
        filter: *mut LogFont,
        callback: extern "system" fn(*const LogFont, *const c_void, u32, isize) -> i32,
        data: isize,
        flags: u32,
    ) -> i32;
}

#[link(name = "msimg32")]
unsafe extern "system" {
    fn AlphaBlend(
        dest: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        source: Handle,
        sx: i32,
        sy: i32,
        sw: i32,
        sh: i32,
        blend: BlendFunction,
    ) -> i32;
}

#[repr(C)]
struct BlendFunction {
    operation: u8,
    flags: u8,
    opacity: u8,
    alpha: u8,
}

#[repr(C)]
#[derive(Default)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    image_size: u32,
    x_pixels_per_meter: i32,
    y_pixels_per_meter: i32,
    colors_used: u32,
    colors_important: u32,
}

pub struct AlphaBitmap {
    bitmap: Handle,
    pixels: *const u8,
    width: i32,
    height: i32,
}

impl AlphaBitmap {
    pub fn new(width: i32, height: i32, bgra: &[u8]) -> io::Result<Self> {
        if width <= 0
            || height <= 0
            || i64::from(width) * i64::from(height) != (bgra.len() / 4) as i64
            || !bgra.len().is_multiple_of(4)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid bitmap size",
            ));
        }
        let info = BitmapInfoHeader {
            size: size_of::<BitmapInfoHeader>() as u32,
            width,
            height: -height,
            planes: 1,
            bit_count: 32,
            ..Default::default()
        };
        let mut pixels = null_mut();
        unsafe {
            let bitmap = CreateDIBSection(0, &info, 0, &mut pixels, 0, 0);
            if bitmap == 0 {
                return Err(io::Error::last_os_error());
            }
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), pixels.cast(), bgra.len());
            Ok(Self {
                bitmap,
                pixels: pixels.cast(),
                width,
                height,
            })
        }
    }

    pub fn draw(&self, dc: Handle, rect: Rect) {
        self.blend(dc, rect, 255);
    }

    pub fn draw_smooth(&self, dc: Handle, rect: Rect) {
        if rect.width() == 0 || rect.height() == 0 {
            return;
        }
        if (rect.width(), rect.height()) == (self.width, self.height)
            || !bitmap_scale::draw(self, dc, rect)
        {
            self.draw(dc, rect);
        }
    }

    pub(crate) fn from_pixmap(pixmap: tiny_skia::Pixmap) -> io::Result<Self> {
        let (width, height) = (pixmap.width() as i32, pixmap.height() as i32);
        let mut pixels = pixmap.take();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Self::new(width, height, &pixels)
    }

    pub fn thumbnail(&self) -> io::Result<Self> {
        let width = (self.width / 2).max(1);
        let height = (self.height / 2).max(1);
        let pixels = unsafe {
            std::slice::from_raw_parts(self.pixels, self.width as usize * self.height as usize * 4)
        };
        let source = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
            self.width as u32,
            self.height as u32,
            pixels,
        )
        .expect("bitmap dimensions match the DIB");
        let reduced = image::imageops::thumbnail(&source, width as u32, height as u32);
        Self::new(width, height, reduced.as_raw())
    }

    pub fn draw_clipped(&self, dc: Handle, rect: Rect, clip: Rect, opacity: u8) {
        if clip.width() == 0 || clip.height() == 0 {
            return;
        }
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            if IntersectClipRect(dc, clip.left, clip.top, clip.right, clip.bottom) > 1 {
                self.blend(dc, rect, opacity);
            }
            RestoreDC(dc, saved);
        }
    }

    fn blend(&self, dc: Handle, rect: Rect, opacity: u8) {
        let area = Rect::from_size(0, 0, self.width, self.height);
        self.with_source(dc, |source| blend_pixels(dc, rect, source, area, opacity));
    }

    fn with_source(&self, dc: Handle, draw: impl FnOnce(Handle)) -> bool {
        unsafe {
            let source = CreateCompatibleDC(dc);
            if source == 0 {
                return false;
            }
            let previous = SelectObject(source, self.bitmap);
            if previous != 0 {
                draw(source);
                SelectObject(source, previous);
            }
            DeleteDC(source);
            previous != 0
        }
    }
}

mod bitmap_scale;

fn blend_pixels(dc: Handle, rect: Rect, source: Handle, area: Rect, opacity: u8) {
    unsafe {
        AlphaBlend(
            dc,
            rect.left,
            rect.top,
            rect.width(),
            rect.height(),
            source,
            area.left,
            area.top,
            area.width(),
            area.height(),
            BlendFunction {
                operation: 0,
                flags: 0,
                opacity,
                alpha: 1,
            },
        );
    }
}

impl Drop for AlphaBitmap {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.bitmap) };
    }
}

#[cfg(test)]
#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetPixel(dc: Handle, x: i32, y: i32) -> u32;
}

#[cfg(test)]
pub fn rendered_pixel(point: Point, draw: impl FnOnce(Handle)) -> io::Result<u32> {
    let target = AlphaBitmap::new(1, 1, &[0; 4])?;
    let dc = unsafe { CreateCompatibleDC(0) };
    if dc == 0 {
        return Err(io::Error::last_os_error());
    }
    let previous = unsafe { SelectObject(dc, target.bitmap) };
    unsafe { SetViewportOrgEx(dc, -point.x, -point.y, null_mut()) };
    draw(dc);
    let color = unsafe { GetPixel(dc, point.x, point.y) };
    unsafe {
        SelectObject(dc, previous);
        DeleteDC(dc);
    }
    Ok(color)
}

#[cfg(test)]
pub fn update_includes(window: Handle, point: Point) -> bool {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetUpdateRgn(window: Handle, region: Handle, erase: i32) -> i32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn PtInRegion(region: Handle, x: i32, y: i32) -> i32;
    }
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        let includes =
            GetUpdateRgn(window, region, 0) > 1 && PtInRegion(region, point.x, point.y) != 0;
        DeleteObject(region);
        includes
    }
}

#[cfg(test)]
#[test]
fn smooth_bitmap_scaling_interpolates_without_changing_unscaled_pixels() -> io::Result<()> {
    let bitmap = AlphaBitmap::new(2, 1, &[0, 0, 0, 255, 255, 255, 255, 255])?;
    let scaled = Rect::from_size(0, 0, 16, 4);
    let middle = rendered_pixel(Point { x: 8, y: 2 }, |dc| bitmap.draw_smooth(dc, scaled))?;
    assert!(
        middle > rgb(48, 48, 48) && middle < rgb(224, 224, 224),
        "{middle:#08x}"
    );
    let native = rendered_pixel(Point { x: 1, y: 0 }, |dc| {
        bitmap.draw_smooth(dc, Rect::from_size(0, 0, 2, 1));
    })?;
    assert_eq!(native, rgb(255, 255, 255));
    let translucent = AlphaBitmap::new(2, 1, &[0, 0, 255, 255, 0, 0, 0, 0])?;
    let edge = rendered_pixel(Point { x: 8, y: 2 }, |dc| {
        fill_color(dc, scaled, rgb(255, 255, 255));
        translucent.draw_smooth(dc, scaled);
    })?;
    assert_eq!(edge & 255, 255);
    assert!((48..224).contains(&((edge >> 16) & 255)), "{edge:#08x}");
    Ok(())
}

#[cfg(test)]
#[test]
fn draws_top_down_alpha_bitmaps() -> io::Result<()> {
    let source = AlphaBitmap::new(1, 2, &[0, 0, 255, 255, 128, 0, 0, 128])?;
    let target = AlphaBitmap::new(4, 4, &[0; 64])?;
    let dc = unsafe { CreateCompatibleDC(0) };
    if dc == 0 {
        return Err(io::Error::last_os_error());
    }
    let colors = unsafe {
        let previous = SelectObject(dc, target.bitmap);
        fill_color(dc, Rect::from_size(0, 0, 4, 4), 0x0000ff00);
        source.draw(dc, Rect::from_size(1, 0, 2, 4));
        let colors = [GetPixel(dc, 1, 0), GetPixel(dc, 1, 3), GetPixel(dc, 0, 0)];
        SelectObject(dc, previous);
        DeleteDC(dc);
        colors
    };
    assert_eq!(colors, [0x000000ff, 0x00807f00, 0x0000ff00]);
    Ok(())
}

#[test]
fn rounded_corners_and_diagonal_strokes_blend_edge_pixels() -> io::Result<()> {
    let background = rgb(0, 0, 0);
    let foreground = rgb(255, 255, 255);
    let shape = Rect::from_size(20, 15, 24, 14);
    let rounded = |point| {
        rendered_pixel(point, |dc| {
            fill_color(dc, shape, background);
            fill_rounded(dc, shape, 5, foreground);
        })
    };
    assert_eq!(rounded(Point { x: 20, y: 15 })?, background);
    assert_eq!(rounded(Point { x: 29, y: 19 })?, foreground);
    assert!((background + 1..foreground).contains(&rounded(Point { x: 21, y: 16 })?));
    assert!((background + 1..foreground).contains(&rounded(Point { x: 42, y: 27 })?));

    let edge = rendered_pixel(Point { x: 25, y: 23 }, |dc| {
        fill_color(dc, shape, background);
        stroke_line(
            dc,
            Point { x: 21, y: 20 },
            Point { x: 29, y: 28 },
            foreground,
        );
    })?;
    assert!(
        (background + 1..foreground).contains(&edge),
        "edge = {edge:#x}"
    );
    Ok(())
}

#[link(name = "comctl32")]
unsafe extern "system" {
    fn InitCommonControlsEx(controls: *const InitControls) -> i32;
    fn SetWindowSubclass(window: Handle, callback: SubclassProc, id: usize, data: usize) -> i32;
    pub fn DefSubclassProc(window: Handle, message: u32, wp: usize, lp: isize) -> isize;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(window: Handle, attribute: u32, value: *const u32, bytes: u32) -> i32;
}

#[link(name = "comdlg32")]
unsafe extern "system" {
    fn GetOpenFileNameW(info: *mut OpenFile) -> i32;
    fn GetSaveFileNameW(info: *mut OpenFile) -> i32;
    fn CommDlgExtendedError() -> u32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    pub fn DragAcceptFiles(window: Handle, accept: i32);
    fn ShellExecuteW(
        window: Handle,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
    ) -> Handle;
    fn DragQueryFileW(drop: Handle, index: u32, path: *mut u16, len: u32) -> u32;
    fn DragQueryPoint(drop: Handle, point: *mut Point) -> i32;
    fn DragFinish(drop: Handle);
    fn SHCreateItemFromParsingName(
        name: *const u16,
        context: *mut c_void,
        interface: *const Guid,
        item: *mut *mut ShellItem,
    ) -> i32;
    fn SHParseDisplayName(
        name: *const u16,
        context: *mut c_void,
        item: *mut *mut c_void,
        attributes: u32,
        found_attributes: *mut u32,
    ) -> i32;
    fn SHOpenFolderAndSelectItems(
        folder: *const c_void,
        count: u32,
        items: *const *const c_void,
        flags: u32,
    ) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn OleInitialize(reserved: *mut c_void) -> i32;
    fn OleUninitialize();
    fn CoTaskMemFree(ptr: *mut c_void);
    fn CoCreateInstance(
        class: *const Guid,
        outer: *mut c_void,
        context: u32,
        interface: *const Guid,
        object: *mut *mut c_void,
    ) -> i32;
}

pub struct Ole;
impl Ole {
    pub fn init() -> io::Result<Self> {
        let code = unsafe { OleInitialize(null_mut()) };
        if code < 0 {
            return Err(io::Error::other(crate::i18n::message(
                "ui.ole.initialization.failed",
                &[format!("{:#x}", code)],
            )));
        }
        Ok(Self)
    }
}
impl Drop for Ole {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

pub fn system_library(name: &str) -> Handle {
    unsafe { LoadLibraryExW(wide(name).as_ptr(), 0, 0x800) }
}

pub fn setup(class: &str, proc: Proc) -> io::Result<()> {
    let rich = wide("Msftedit.dll");
    // Both handles remain loaded for the lifetime of all native controls.
    unsafe {
        SetProcessDpiAwarenessContext(-4);
        if LoadLibraryW(rich.as_ptr()) == 0 {
            return Err(io::Error::last_os_error());
        }
        let common = InitControls {
            size: size_of::<InitControls>() as u32,
            classes: 0x0004 | 0x0008, // ICC_BAR_CLASSES | ICC_TAB_CLASSES
        };
        if InitCommonControlsEx(&common) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    register_class(class, proc)
}

pub fn register_class(class: &str, proc: Proc) -> io::Result<()> {
    const MAKER_ICON: usize = 101;
    let class = wide(class);
    unsafe {
        let instance = GetModuleHandleW(null());
        let maker_icon = LoadIconW(instance, MAKER_ICON as *const u16);
        let description = WindowClass {
            size: size_of::<WindowClass>() as u32,
            style: 0x000b,
            proc: Some(proc),
            class_extra: 0,
            window_extra: 0,
            instance,
            icon: if maker_icon != 0 {
                maker_icon
            } else {
                LoadIconW(0, 32512 as *const u16)
            },
            cursor: LoadCursorW(0, 32512 as *const u16),
            background: 0,
            menu: null(),
            name: class.as_ptr(),
            icon_small: 0,
        };
        if RegisterClassExW(&description) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub fn main_window(class: &str) -> io::Result<Handle> {
    let default = i32::MIN;
    let (class, title) = (wide(class), wide("Maker"));
    let handle = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0x02cf0000,
            default,
            default,
            1140,
            760,
            0,
            0,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if handle == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(handle)
    }
}

pub fn tool_window(class: &str, label: &str, parent: Handle, size: Point) -> io::Result<Handle> {
    let frame = relative_rect(parent, 0);
    let (class, label) = (wide(class), wide(label));
    let handle = unsafe {
        CreateWindowExW(
            0x80,
            class.as_ptr(),
            label.as_ptr(),
            0x02c80000,
            frame.left + ((frame.width() - size.x) / 2).max(0),
            frame.top + ((frame.height() - size.y) / 2).max(0),
            size.x,
            size.y,
            parent,
            0,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if handle == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(handle)
    }
}

pub fn enable_window_resize(window: Handle) {
    const GWL_STYLE: i32 = -16;
    const WS_THICKFRAME_AND_MAXIMIZE: i32 = 0x0005_0000;
    unsafe {
        let style = GetWindowLongW(window, GWL_STYLE);
        SetWindowLongW(window, GWL_STYLE, style | WS_THICKFRAME_AND_MAXIMIZE);
        SetWindowPos(window, 0, 0, 0, 0, 0, 0x0037); // frame changed, retain position and size
    }
}

pub fn next_dialog_control(window: Handle, current: Handle, previous: bool) {
    unsafe {
        SetFocus(GetNextDlgTabItem(window, current, i32::from(previous)));
    }
}

pub fn is_child(parent: Handle, window: Handle) -> bool {
    parent != 0 && (window == parent || unsafe { GetParent(window) } == parent)
}

pub fn child(
    parent: Handle,
    id: usize,
    class: &str,
    title: &str,
    style: u32,
) -> io::Result<Handle> {
    let (class, title) = (wide(class), wide(title));
    let handle = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_CHILD | 0x04000000 | style,
            0,
            0,
            0,
            0,
            parent,
            id as Handle,
            GetModuleHandleW(null()),
            null(),
        )
    };
    if handle == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(handle)
    }
}

pub fn system_program(name: &str) -> io::Result<std::path::PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let size = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if size == 0 || size >= buffer.len() {
        return Err(io::Error::last_os_error());
    }
    use std::os::windows::ffi::OsStringExt;
    Ok(std::path::PathBuf::from(std::ffi::OsString::from_wide(&buffer[..size])).join(name))
}

pub fn send(window: Handle, message: u32, wp: usize, lp: isize) -> isize {
    unsafe { SendMessageW(window, message, wp, lp) }
}
pub fn show(window: Handle, visible: bool) {
    if defer_child(window, None, Some(visible), false) {
        return;
    }
    unsafe {
        if is_shown(window) != visible {
            ShowWindow(window, if visible { 8 } else { 0 });
        }
    }
}

pub fn is_shown(window: Handle) -> bool {
    unsafe { GetWindowLongW(window, -16) as u32 & 0x10000000 != 0 }
}

pub fn enable_control(window: Handle, enabled: bool) {
    if (unsafe { IsWindowEnabled(window) } != 0) != enabled {
        unsafe { EnableWindow(window, i32::from(enabled)) };
        repaint(window);
    }
}

pub fn tooltip_window(owner: Handle) -> Handle {
    let class = wide("tooltips_class32");
    unsafe {
        CreateWindowExW(
            8, // WS_EX_TOPMOST
            class.as_ptr(),
            null(),
            0x80000003, // WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX
            0,
            0,
            0,
            0,
            owner,
            0,
            GetModuleHandleW(null()),
            null(),
        )
    }
}

pub fn tooltip_label(tooltip: Handle, control: Handle, label: &[u16], update: bool) {
    if tooltip == 0 {
        return;
    }
    let info = ToolInfo {
        size: size_of::<ToolInfo>() as u32,
        flags: 0x11, // TTF_IDISHWND | TTF_SUBCLASS
        owner: unsafe { GetParent(control) },
        tool: control as usize,
        rect: Rect::default(),
        instance: 0,
        text: label.as_ptr(),
        data: 0,
    };
    let message = if update { 0x0439 } else { 0x0432 };
    send(tooltip, message, 0, &info as *const _ as isize);
}

pub fn tooltip_colors(tooltip: Handle, background: u32, foreground: u32) {
    if tooltip != 0 {
        send(tooltip, 0x0413, background as usize, 0);
        send(tooltip, 0x0414, foreground as usize, 0);
    }
}

pub struct Tooltips {
    window: Handle,
    labels: RefCell<HashMap<Handle, Vec<u16>>>,
}

impl Tooltips {
    pub fn new(window: Handle) -> Self {
        Self {
            window: tooltip_window(window),
            labels: RefCell::new(HashMap::new()),
        }
    }

    pub fn colors(&self, background: u32, foreground: u32) {
        tooltip_colors(self.window, background, foreground);
    }

    pub fn control(&self, control: Handle, label: &str) {
        if self.window == 0 {
            return;
        }
        let mut labels = self.labels.borrow_mut();
        let previous = labels.get(&control);
        if previous.is_some_and(|text| label.encode_utf16().chain([0]).eq(text.iter().copied())) {
            return;
        }
        let text = wide(label);
        let info = ToolInfo {
            size: size_of::<ToolInfo>() as u32,
            flags: 0x11, // TTF_SUBCLASS | TTF_IDISHWND
            owner: unsafe { GetParent(control) },
            tool: control as usize,
            rect: Rect::default(),
            instance: 0,
            text: text.as_ptr(),
            data: 0,
        };
        let message = if previous.is_some() { 0x0439 } else { 0x0432 };
        send(self.window, message, 0, &info as *const _ as isize);
        labels.insert(control, text);
    }
}

impl Drop for Tooltips {
    fn drop(&mut self) {
        if self.window != 0 {
            unsafe { DestroyWindow(self.window) };
        }
    }
}

pub fn window_at(from: Handle, point: Point) -> (Handle, Point) {
    let screen = map_point(from, 0, point);
    let target = unsafe { GetAncestor(window_from_screen_point(screen), 2) };
    (target, map_point(0, target, screen))
}

pub fn window_from_screen_point(point: Point) -> Handle {
    unsafe { WindowFromPoint(point) }
}

#[repr(C)]
struct MonitorInfo {
    size: u32,
    monitor: Rect,
    work: Rect,
    flags: u32,
}

pub fn fullscreen(window: Handle, saved: Option<SavedWindow>) -> bool {
    const GWL_STYLE: i32 = -16;
    const FRAME: i32 = 0x00cf0000;
    unsafe {
        let style = GetWindowLongW(window, GWL_STYLE);
        if let Some(saved) = saved {
            SetWindowLongW(window, GWL_STYLE, style | FRAME);
            ShowWindow(window, 9);
            SetWindowPos(
                window,
                0,
                saved.normal.left,
                saved.normal.top,
                saved.normal.width(),
                saved.normal.height(),
                0x0034,
            );
            if saved.maximized {
                ShowWindow(window, 3);
            }
        } else {
            let mut info = MonitorInfo {
                size: size_of::<MonitorInfo>() as u32,
                monitor: Rect::default(),
                work: Rect::default(),
                flags: 0,
            };
            if GetMonitorInfoW(MonitorFromWindow(window, 2), &mut info) == 0 {
                return false;
            }
            if style & 0x01000000 != 0 {
                ShowWindow(window, 9);
            }
            SetWindowLongW(
                window,
                GWL_STYLE,
                GetWindowLongW(window, GWL_STYLE) & !FRAME,
            );
            let rect = info.monitor;
            SetWindowPos(
                window,
                0,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                0x0034,
            );
        }
    }
    true
}

pub fn window_placement(window: Handle) -> Option<SavedWindow> {
    let mut placement = WindowPlacement {
        length: std::mem::size_of::<WindowPlacement>() as u32,
        flags: 0,
        show: 0,
        min: Point::default(),
        max: Point::default(),
        normal: Rect::default(),
    };
    (unsafe { GetWindowPlacement(window, &mut placement) } != 0).then_some(SavedWindow {
        normal: placement.normal,
        maximized: placement.show == 3 || placement.flags & 2 != 0,
    })
}

pub fn position_main_window(window: Handle, saved: SavedWindow) {
    if i64::from(saved.normal.right) - i64::from(saved.normal.left) < 320
        || i64::from(saved.normal.bottom) - i64::from(saved.normal.top) < 240
    {
        return;
    }
    let placement = WindowPlacement {
        length: std::mem::size_of::<WindowPlacement>() as u32,
        flags: 0,
        show: 0,
        min: Point { x: -1, y: -1 },
        max: Point { x: -1, y: -1 },
        normal: saved.normal,
    };
    unsafe {
        SetWindowPlacement(window, &placement);
    }
}

pub fn show_main_window(window: Handle, maximized: bool) {
    unsafe {
        ShowWindow(window, if maximized { 3 } else { 5 });
    }
}

pub fn show_overlay(window: Handle, rect: Rect) {
    if defer_child(window, Some(rect), Some(true), true) {
        return;
    }
    unsafe {
        let flags = if relative_rect(window, GetParent(window)) == rect {
            0x0053
        } else {
            0x0050 | SWP_NOCOPYBITS | SWP_DEFERERASE
        };
        SetWindowPos(
            window,
            0,
            rect.left,
            rect.top,
            rect.width(),
            rect.height(),
            flags,
        );
    }
}

#[derive(Default)]
struct ChildPlacement {
    window: Handle,
    rect: Option<Rect>,
    visible: Option<bool>,
    raise: bool,
}

struct ChildLayout {
    parent: Handle,
    indices: HashMap<Handle, usize>,
    placements: Vec<ChildPlacement>,
}

thread_local! {
    static CHILD_LAYOUT: RefCell<Option<ChildLayout>> = const { RefCell::new(None) };
}

fn defer_child(window: Handle, rect: Option<Rect>, visible: Option<bool>, raise: bool) -> bool {
    CHILD_LAYOUT.with_borrow_mut(|slot| {
        let Some(layout) = slot.as_mut() else {
            return false;
        };
        if window == 0 || unsafe { GetParent(window) } != layout.parent {
            return false;
        }
        let index = *layout.indices.entry(window).or_insert_with(|| {
            layout.placements.push(ChildPlacement {
                window,
                ..ChildPlacement::default()
            });
            layout.placements.len() - 1
        });
        let placement = &mut layout.placements[index];
        placement.rect = rect.or(placement.rect);
        placement.visible = visible.or(placement.visible);
        placement.raise |= raise;
        true
    })
}

pub fn batch_child_layout(parent: Handle, layout: impl FnOnce()) {
    CHILD_LAYOUT.with_borrow_mut(|slot| {
        assert!(slot.is_none());
        *slot = Some(ChildLayout {
            parent,
            indices: HashMap::new(),
            placements: Vec::new(),
        });
    });
    layout();
    let placements = CHILD_LAYOUT.with_borrow_mut(|slot| slot.take().unwrap().placements);
    let mut exposed: Option<Rect> = None;
    let changed: Vec<_> = placements
        .into_iter()
        .filter_map(|placement| {
            let window = placement.window;
            let mut flags = SWP_NOACTIVATE | SWP_DEFERERASE;
            let old = (placement.rect.is_some() || placement.visible == Some(false))
                .then(|| relative_rect(window, parent));
            let rect = placement.rect.filter(|rect| Some(*rect) != old);
            if rect.is_none() {
                flags |= SWP_NOSIZE | SWP_NOMOVE;
            } else {
                flags |= SWP_NOCOPYBITS;
            }
            let was_visible = (placement.visible.is_some() || rect.is_some()) && is_shown(window);
            let visible = placement.visible.filter(|&visible| visible != was_visible);
            if let Some(old) = old
                && (rect.is_some() || visible == Some(false))
                && was_visible
            {
                exposed = Some(exposed.map_or(old, |area| Rect {
                    left: area.left.min(old.left),
                    top: area.top.min(old.top),
                    right: area.right.max(old.right),
                    bottom: area.bottom.max(old.bottom),
                }));
            }
            if let Some(visible) = visible {
                flags |= if visible {
                    SWP_SHOWWINDOW
                } else {
                    SWP_HIDEWINDOW
                };
            }
            if !placement.raise {
                flags |= SWP_NOZORDER;
            }
            (rect.is_some() || visible.is_some() || placement.raise).then_some((
                window,
                rect.unwrap_or_default(),
                flags,
            ))
        })
        .collect();
    if changed.is_empty() {
        return;
    }
    unsafe {
        let mut batch = BeginDeferWindowPos(changed.len() as i32);
        for &(window, rect, flags) in &changed {
            if batch == 0 {
                break;
            }
            batch = DeferWindowPos(
                batch,
                window,
                0,
                rect.left,
                rect.top,
                rect.width(),
                rect.height(),
                flags,
            );
        }
        if batch == 0 || EndDeferWindowPos(batch) == 0 {
            for (window, rect, flags) in changed {
                SetWindowPos(
                    window,
                    0,
                    rect.left,
                    rect.top,
                    rect.width(),
                    rect.height(),
                    flags,
                );
            }
        }
    }
    if let Some(exposed) = exposed {
        repaint_rect(parent, exposed);
    }
}

impl Rect {
    pub fn from_size(left: i32, top: i32, width: i32, height: i32) -> Self {
        Self {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }
    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
    pub fn has(self, point: Point) -> bool {
        point.x >= self.left && point.x < self.right && point.y >= self.top && point.y < self.bottom
    }
}

impl Point {
    pub fn packed(value: isize) -> Self {
        Self {
            x: value as i16 as i32,
            y: (value >> 16) as i16 as i32,
        }
    }
}

pub fn map_point(from: Handle, to: Handle, mut point: Point) -> Point {
    unsafe {
        MapWindowPoints(from, to, &mut point, 1);
    }
    point
}

pub fn relative_rect(window: Handle, parent: Handle) -> Rect {
    let mut rect = Rect::default();
    unsafe {
        GetWindowRect(window, &mut rect);
        MapWindowPoints(0, parent, (&mut rect as *mut Rect).cast(), 2);
    }
    rect
}

pub fn clip_client(window: Handle, rect: Rect) {
    unsafe {
        let region = CreateRectRgn(rect.left, rect.top, rect.right, rect.bottom);
        if region != 0 && SetWindowRgn(window, region, 1) == 0 {
            DeleteObject(region);
        }
    }
}

pub fn clear_clip(window: Handle) {
    unsafe {
        SetWindowRgn(window, 0, 1);
    }
}

pub fn combo_info(window: Handle) -> ComboBoxInfo {
    let mut info: ComboBoxInfo = unsafe { std::mem::zeroed() };
    info.size = size_of::<ComboBoxInfo>() as u32;
    send(window, 0x0164, 0, &mut info as *mut _ as isize);
    info
}

pub fn paint_window_frame(window: Handle, brush: Handle) -> bool {
    paint_window_frame_with_scroll(window, brush, |_, _| {})
}

pub fn paint_window_frame_with_scroll(
    window: Handle,
    brush: Handle,
    draw: impl FnOnce(Handle, Rect),
) -> bool {
    let dc = unsafe { GetWindowDC(window) };
    if dc == 0 {
        return false;
    }
    let outer = relative_rect(window, 0);
    let origin = map_point(window, 0, Point::default());
    let client = bounds(window);
    let x = origin.x - outer.left;
    let y = origin.y - outer.top;
    let right = x + client.width();
    let bottom = y + client.height();
    for band in [
        Rect::from_size(0, 0, outer.width(), y),
        Rect::from_size(0, bottom, outer.width(), outer.height() - bottom),
        Rect::from_size(0, y, x, client.height()),
        Rect::from_size(right, y, outer.width() - right, client.height()),
    ] {
        fill(dc, band, brush);
    }
    draw(
        dc,
        Rect::from_size(
            right,
            y,
            (outer.width() - right - x).max(0),
            client.height(),
        ),
    );
    unsafe { ReleaseDC(window, dc) };
    true
}

pub fn with_window_dc(window: Handle, draw: impl FnOnce(Handle)) -> bool {
    let dc = unsafe { GetWindowDC(window) };
    if dc == 0 {
        return false;
    }
    draw(dc);
    unsafe { ReleaseDC(window, dc) };
    true
}

pub fn hide_native_vertical_scroll(window: Handle, recalculate: bool) {
    const GWL_STYLE: i32 = -16;
    unsafe {
        let style = GetWindowLongW(window, GWL_STYLE);
        let visible = style & WS_VSCROLL as i32 != 0;
        if visible {
            SetWindowLongW(window, GWL_STYLE, style & !(WS_VSCROLL as i32));
        }
        if visible || recalculate {
            SetWindowPos(window, 0, 0, 0, 0, 0, 0x0037);
        }
    }
}

pub fn show_native_horizontal_scroll(window: Handle, visible: bool) {
    const GWL_STYLE: i32 = -16;
    unsafe {
        let shown = GetWindowLongW(window, GWL_STYLE) & WS_HSCROLL as i32 != 0;
        if shown != visible {
            ShowScrollBar(window, 0, i32::from(visible)); // SB_HORZ
        }
    }
}

fn paint_region(window: Handle, draw: impl FnOnce(Handle, Rect, Rect)) {
    let mut context: PaintStruct = unsafe { std::mem::zeroed() };
    let dc = unsafe { BeginPaint(window, &mut context) };
    if dc != 0 {
        draw(dc, bounds(window), context.rect);
    }
    unsafe {
        EndPaint(window, &context);
    }
}

pub fn paint_client(window: Handle, draw: impl FnOnce(Handle, Rect)) {
    paint_region(window, |dc, area, _| draw(dc, area));
}

pub fn buffered_paint(window: Handle, draw: impl FnOnce(Handle, Rect)) {
    paint_region(window, |dc, area, dirty| {
        buffered_draw(dc, dirty, |buffer| draw(buffer, area))
    });
}

pub fn buffered_draw(dc: Handle, dirty: Rect, draw: impl FnOnce(Handle)) {
    let (width, height) = (dirty.width(), dirty.height());
    if width == 0 || height == 0 {
        return;
    }
    unsafe {
        let buffer = CreateCompatibleDC(dc);
        let bitmap = CreateCompatibleBitmap(dc, width, height);
        if buffer != 0 && bitmap != 0 {
            let previous = SelectObject(buffer, bitmap);
            SetViewportOrgEx(buffer, -dirty.left, -dirty.top, null_mut());
            draw(buffer);
            SetViewportOrgEx(buffer, 0, 0, null_mut());
            BitBlt(
                dc, dirty.left, dirty.top, width, height, buffer, 0, 0, 0x00cc0020,
            );
            SelectObject(buffer, previous);
        } else {
            draw(dc);
        }
        if bitmap != 0 {
            DeleteObject(bitmap);
        }
        if buffer != 0 {
            DeleteDC(buffer);
        }
    }
}

pub fn watch_mouse(window: Handle) {
    let track = TrackMouse {
        size: size_of::<TrackMouse>() as u32,
        flags: 2,
        window,
        hover_time: 0,
    };
    unsafe {
        TrackMouseEvent(&track);
    }
}

pub fn cursor(id: usize) {
    unsafe {
        SetCursor(LoadCursorW(0, id as *const u16));
    }
}

pub fn cursor_position() -> Option<Point> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
    }
    let mut point = Point::default();
    (unsafe { GetCursorPos(&mut point) } != 0).then_some(point)
}

pub fn subclass(window: Handle, proc: SubclassProc, data: usize) {
    unsafe {
        SetWindowSubclass(window, proc, 1, data);
    }
}

pub fn scrollbar(window: Handle, horizontal: bool) -> Option<ScrollInfo> {
    let mut info = ScrollInfo {
        size: size_of::<ScrollInfo>() as u32,
        mask: 7,
        min: 0,
        max: 0,
        page: 0,
        position: 0,
        track: 0,
    };
    let result = unsafe { GetScrollInfo(window, i32::from(!horizontal), &mut info) };
    (result != 0).then_some(info)
}

pub fn rich_edit_horizontal_scroll(window: Handle) -> Option<ScrollInfo> {
    const IID: Guid = Guid(
        0x8d33f740,
        0xcf58,
        0x11ce,
        [0xa8, 0x9d, 0, 0xaa, 0, 0x6c, 0xad, 0xc5],
    );
    let service = editor_interface::<TextServices>(window, &IID)?;
    let mut info = ScrollInfo::default();
    let mut page = 0;
    let mut enabled = 0;
    unsafe {
        let table = &*(*service).vtable;
        let result = (table.horizontal_scroll)(
            service,
            &mut info.min,
            &mut info.max,
            &mut info.position,
            &mut page,
            &mut enabled,
        );
        (table.unknown.release)(service.cast());
        if result < 0 {
            return None;
        }
    }
    info.page = page.max(0) as u32;
    if enabled == 0 {
        info.max = info.min;
    }
    Some(info)
}

impl ScrollInfo {
    pub fn for_range(min: i32, max: i32, page: u32, position: i32) -> Self {
        Self {
            size: 0,
            mask: 0,
            track: 0,
            min,
            max,
            page,
            position,
        }
    }
}

pub fn set_scroll_thumb(window: Handle, horizontal: bool, position: i32) {
    let info = ScrollInfo {
        size: size_of::<ScrollInfo>() as u32,
        mask: 4,
        min: 0,
        max: 0,
        page: 0,
        position,
        track: 0,
    };
    unsafe {
        SetScrollInfo(window, i32::from(!horizontal), &info, 0);
    }
}

pub fn title_theme(window: Handle, dark: bool, background: u32, foreground: u32) {
    for (attribute, value) in [(20, u32::from(dark)), (35, background), (36, foreground)] {
        unsafe {
            DwmSetWindowAttribute(window, attribute, &value, 4);
        }
    }
}
pub fn place(window: Handle, x: i32, y: i32, width: i32, height: i32) {
    let area = Rect::from_size(x, y, width.max(0), height.max(0));
    if defer_child(window, Some(area), None, false) {
        return;
    }
    unsafe {
        if relative_rect(window, GetParent(window)) != area {
            SetWindowPos(
                window,
                0,
                x,
                y,
                area.width(),
                area.height(),
                4 | SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_DEFERERASE,
            );
        }
    }
}
pub fn bounds(window: Handle) -> Rect {
    let mut rect = Rect::default();
    unsafe { GetClientRect(window, &mut rect) };
    rect
}
pub fn redraw(window: Handle) {
    unsafe {
        InvalidateRect(window, null(), 1);
    }
}

pub fn repaint(window: Handle) {
    unsafe {
        InvalidateRect(window, null(), 0);
    }
}

pub fn with_client_dc(window: Handle, draw: impl FnOnce(Handle)) {
    let dc = unsafe { GetDC(window) };
    if dc != 0 {
        draw(dc);
        unsafe { ReleaseDC(window, dc) };
    }
}

pub fn with_clip(dc: Handle, clip: Rect, draw: impl FnOnce()) {
    let saved = unsafe { SaveDC(dc) };
    if saved != 0 {
        if unsafe { IntersectClipRect(dc, clip.left, clip.top, clip.right, clip.bottom) } > 1 {
            draw();
        }
        unsafe { RestoreDC(dc, saved) };
    }
}

pub fn editor_read_only(window: Handle) -> bool {
    unsafe { (GetWindowLongW(window, -16) & 0x0800) != 0 } // GWL_STYLE, ES_READONLY
}

pub fn repaint_rect(window: Handle, rect: Rect) {
    unsafe {
        InvalidateRect(window, &rect, 0);
    }
}

pub fn client_animations() -> bool {
    let mut enabled = 1;
    unsafe {
        SystemParametersInfoW(0x1042, 0, (&mut enabled as *mut i32).cast(), 0);
    }
    enabled != 0
}

pub fn wheel_scroll_lines() -> u32 {
    let mut lines = 3u32;
    unsafe {
        SystemParametersInfoW(0x0068, 0, (&mut lines as *mut u32).cast(), 0);
    }
    lines
}

pub fn merge_queued_wheel(message: &mut Msg) {
    let flags = message.wparam & 0xffff;
    let mut delta = (message.wparam >> 16) as i16;
    if delta == 0 || flags & 0x0c != 0 {
        return;
    }
    let mut next: Msg = unsafe { std::mem::zeroed() };
    // Only combine adjacent input to the same control without crossing another action.
    for _ in 0..15 {
        if unsafe { PeekMessageW(&mut next, 0, 0, 0, 0) } == 0
            || next.window != message.window
            || next.message != WM_MOUSEWHEEL
            || next.wparam & 0xffff != flags
        {
            break;
        }
        let movement = (next.wparam >> 16) as i16;
        let Some(total) = delta
            .checked_add(movement)
            .filter(|_| delta.signum() == movement.signum())
        else {
            break;
        };
        if unsafe { PeekMessageW(&mut next, message.window, WM_MOUSEWHEEL, WM_MOUSEWHEEL, 1) } == 0
        {
            break;
        }
        delta = total;
    }
    message.wparam = flags | ((delta as u16 as usize) << 16);
}

pub fn editor_character_at(window: Handle, point: Point) -> i32 {
    send(window, 0x00d7, 0, &point as *const _ as isize).max(0) as i32
}

#[repr(C)]
struct TextRange {
    range: Selection,
    output: *mut u16,
}

fn read_editor_range(window: Handle, start: i32, end: i32, buffer: &mut [u16]) -> usize {
    let range = TextRange {
        range: Selection { start, end },
        output: buffer.as_mut_ptr(),
    };
    send(window, 0x0400 + 75, 0, &range as *const _ as isize).max(0) as usize
}

pub fn editor_range(window: Handle, start: i32, end: i32) -> String {
    let mut buffer = vec![0u16; (end - start).max(0) as usize + 1];
    let read = read_editor_range(window, start, end, &mut buffer);
    String::from_utf16_lossy(&buffer[..read.min(buffer.len() - 1)]).replace('\r', "\n")
}

pub fn editor_matches(window: Handle, saved: &[u16]) -> bool {
    if editor_size(window) != saved.len() {
        return false;
    }
    const CHUNK: usize = 2048;
    let mut buffer = [0u16; CHUNK + 2];
    let mut start = 0;
    while start < saved.len() {
        let mut end = (start + CHUNK).min(saved.len());
        if end < saved.len() && utf16_pair(saved[end - 1], saved[end]) {
            end += 1;
        }
        let expected = &saved[start..end];
        let read = read_editor_range(window, start as i32, end as i32, &mut buffer);
        if read != expected.len() || buffer[..read] != *expected {
            return false;
        }
        start = end;
    }
    true
}

fn utf16_pair(high: u16, low: u16) -> bool {
    (0xd800..=0xdbff).contains(&high) && (0xdc00..=0xdfff).contains(&low)
}

pub fn visit_editor_utf16(
    window: Handle,
    mut visit: impl FnMut(&[u16]) -> io::Result<()>,
) -> io::Result<()> {
    const CHUNK: usize = 4096;
    let size = editor_size(window);
    let mut buffer = [0u16; CHUNK + 2];
    let mut offset = 0;
    while offset < size {
        // Read one extra unit so Rich Edit receives the whole character at this boundary.
        let limit = (offset + CHUNK + 1).min(size);
        let read = read_editor_range(window, offset as i32, limit as i32, &mut buffer);
        if read != limit - offset {
            return Err(io::Error::other("Could not read the full editor range"));
        }
        let count = if read > CHUNK && !utf16_pair(buffer[CHUNK - 1], buffer[CHUNK]) {
            CHUNK
        } else {
            read
        };
        visit(&buffer[..count])?;
        offset += count;
    }
    Ok(())
}

pub fn editor_line_break_before(window: Handle, position: i32) -> bool {
    let mut buffer = [0u16; 4];
    read_editor_range(window, position - 1, position, &mut buffer) > 0
        && matches!(buffer[0], 10..=13 | 0x2029)
}

pub fn move_path(source: &std::path::Path, target: &std::path::Path) -> io::Result<()> {
    let from = wide(source);
    let to = wide(target);
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
pub fn painting(window: Handle, enabled: bool) {
    send(window, 0x000b, usize::from(enabled), 0);
}

pub fn title(window: Handle, value: &str) {
    unsafe { SetWindowTextW(window, wide(value).as_ptr()) };
}
pub fn edit_hint(window: Handle, value: &str) {
    let hint = wide(value);
    send(window, 0x1501, 0, hint.as_ptr() as isize);
}
pub fn caption(window: Handle) -> String {
    let count = unsafe { GetWindowTextLengthW(window) }.max(0) + 1;
    let mut bytes = vec![0u16; count as usize];
    let copied = unsafe { GetWindowTextW(window, bytes.as_mut_ptr(), count) }.max(0);
    String::from_utf16_lossy(&bytes[..copied as usize])
}

pub fn message(window: Handle, body: &str, title: &str, style: u32) -> i32 {
    let body = wide(body);
    let title = wide(title);
    unsafe { MessageBoxW(window, body.as_ptr(), title.as_ptr(), style) }
}

pub fn shell_open(window: Handle, target: &OsStr) -> io::Result<()> {
    let target = wide(target);
    let result = unsafe {
        ShellExecuteW(
            window,
            wide("open").as_ptr(),
            target.as_ptr(),
            null(),
            null(),
            1,
        )
    };
    if result <= 32 {
        Err(io::Error::other(crate::i18n::message(
            "ui.could.not.open.in.the.browser",
            &[(result).to_string()],
        )))
    } else {
        Ok(())
    }
}

pub fn reveal_in_explorer(path: &Path) -> io::Result<()> {
    let path = wide(path.as_os_str());
    unsafe {
        let mut item = null_mut();
        let result = SHParseDisplayName(path.as_ptr(), null_mut(), &mut item, 0, null_mut());
        if result < 0 {
            return Err(io::Error::from_raw_os_error(result));
        }
        let result = SHOpenFolderAndSelectItems(item, 0, null(), 0);
        CoTaskMemFree(item);
        if result < 0 {
            return Err(io::Error::from_raw_os_error(result));
        }
    }
    Ok(())
}

pub fn open_html_file(window: Handle, path: &std::path::Path) -> io::Result<()> {
    #[link(name = "shlwapi")]
    unsafe extern "system" {
        fn AssocQueryStringW(
            flags: u32,
            value: u32,
            association: *const u16,
            verb: *const u16,
            output: *mut u16,
            length: *mut u32,
        ) -> i32;
    }
    const PROTOCOL: u32 = 0x1000;
    const EXECUTABLE: u32 = 2;
    let mut program = vec![0u16; 32_768];
    let mut length = program.len() as u32;
    let found = unsafe {
        AssocQueryStringW(
            PROTOCOL,
            EXECUTABLE,
            wide("https").as_ptr(),
            null(),
            program.as_mut_ptr(),
            &mut length,
        )
    };
    if found == 0 {
        let browser =
            OsString::from_wide(&program[..(length as usize).saturating_sub(1).min(program.len())]);
        if std::path::Path::new(&browser).is_absolute()
            && std::process::Command::new(browser)
                .arg(path)
                .spawn()
                .is_ok()
        {
            return Ok(());
        }
    }
    shell_open(window, path.as_os_str())
}

pub fn recycle_paths(window: Handle, paths: &[PathBuf]) -> io::Result<bool> {
    shell_file_operation(window, paths, None)
}

pub fn copy_paths(window: Handle, paths: &[PathBuf], folder: &std::path::Path) -> io::Result<bool> {
    shell_file_operation(window, paths, Some(folder))
}

fn shell_file_operation(
    window: Handle,
    paths: &[PathBuf],
    folder: Option<&std::path::Path>,
) -> io::Result<bool> {
    const CLASS: Guid = Guid(
        0x3ad05575,
        0x8857,
        0x4850,
        [0x92, 0x77, 0x11, 0xb8, 0x5b, 0xdb, 0x8e, 0x09],
    );
    const IID: Guid = Guid(
        0x947aab5f,
        0x0a5c,
        0x4c13,
        [0xb4, 0xd6, 0x4b, 0xf7, 0x83, 0x6f, 0xc9, 0xf8],
    );
    let check = |result: i32| {
        if result < 0 {
            let message = if folder.is_some() {
                crate::i18n::text("ui.could.not.copy.the.files")
            } else {
                crate::i18n::text("ui.could.not.move.the.items.to.the")
            };
            Err(io::Error::other(format!("{message} ({result:#x})")))
        } else {
            Ok(())
        }
    };
    unsafe {
        let mut operation: *mut FileOperation = null_mut();
        check(CoCreateInstance(
            &CLASS,
            null_mut(),
            1,
            &IID,
            (&mut operation as *mut *mut FileOperation).cast(),
        ))?;
        let api = &*(*operation).vtable;
        let item = |path: &std::path::Path| {
            let mut item = null_mut();
            check(SHCreateItemFromParsingName(
                wide(path).as_ptr(),
                null_mut(),
                &SHELL_ITEM_IID,
                &mut item,
            ))?;
            Ok::<_, io::Error>(item)
        };
        let result = (|| {
            (api.owner)(operation, window);
            let flags = if folder.is_some() {
                0x0008
            } else {
                0x0008_0000 | 0x0040
            };
            check((api.flags)(operation, flags))?;
            let target = folder.map(item).transpose()?;
            let queued = (|| {
                for path in paths {
                    let source = item(path)?;
                    let result = if let Some(target) = target {
                        (api.copy)(operation, source, target, null(), null_mut())
                    } else {
                        (api.delete)(operation, source, null_mut())
                    };
                    ((*(*source).vtable).release)(source);
                    check(result)?;
                }
                Ok::<(), io::Error>(())
            })();
            if let Some(target) = target {
                ((*(*target).vtable).release)(target);
            }
            queued?;
            check((api.perform)(operation))?;
            let mut aborted = 0;
            check((api.aborted)(operation, &mut aborted))?;
            Ok(aborted == 0)
        })();
        (api.release)(operation);
        result
    }
}

pub fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
pub fn brush(color: u32) -> Handle {
    unsafe { CreateSolidBrush(color) }
}
pub fn fill(dc: Handle, rect: Rect, brush: Handle) {
    unsafe {
        FillRect(dc, &rect, brush);
    }
}
pub fn font(height: i32) -> Handle {
    named_font("Segoe UI", height)
}

pub fn italic_font(height: i32) -> Handle {
    let face = wide("Segoe UI");
    unsafe { CreateFontW(-height, 0, 0, 0, 400, 1, 0, 0, 1, 0, 0, 5, 0, face.as_ptr()) }
}

pub fn font_families(window: Handle) -> Vec<String> {
    extern "system" fn collect(font: *const LogFont, _: *const c_void, _: u32, data: isize) -> i32 {
        let face = unsafe { &(*font).face };
        let end = face.iter().position(|&ch| ch == 0).unwrap_or(face.len());
        let name = String::from_utf16_lossy(&face[..end]);
        if !name.is_empty() && !name.starts_with('@') {
            unsafe { &mut *(data as *mut Vec<String>) }.push(name);
        }
        1
    }

    let mut names = Vec::new();
    unsafe {
        let dc = GetDC(window);
        if dc != 0 {
            let mut filter: LogFont = std::mem::zeroed();
            filter.charset = 1; // DEFAULT_CHARSET enumerates every available family.
            EnumFontFamiliesExW(dc, &mut filter, collect, &mut names as *mut _ as isize, 0);
            ReleaseDC(window, dc);
        }
    }
    names.sort_by_cached_key(|name: &String| name.to_lowercase());
    names.dedup_by(|a, b| a.to_lowercase() == b.to_lowercase());
    names
}

pub fn named_font(family: &str, height: i32) -> Handle {
    let face = wide(family);
    unsafe { CreateFontW(-height, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr()) }
}

pub fn cell_size(window: Handle, font: Handle) -> Point {
    let mut measure = Point { x: 8, y: 17 };
    unsafe {
        let dc = GetDC(window);
        if dc != 0 {
            let old = SelectObject(dc, font);
            GetTextExtentPoint32W(dc, [b'M' as u16].as_ptr(), 1, &mut measure);
            if old != 0 {
                SelectObject(dc, old);
            }
            ReleaseDC(window, dc);
        }
    }
    measure
}

pub fn editor_space_width(parent: Handle, family: &str, points: i32) -> Option<f32> {
    let editor = child(parent, 0, "RICHEDIT50W", "", ES_MULTILINE | ES_AUTOHSCROLL).ok()?;
    place(editor, 0, 0, 2048, 48);
    const SAMPLE: &str = "                                x";
    set_editor_text(editor, SAMPLE);
    char_format(editor, 4, 0, None, Some((family, points)));
    let x = |position| {
        let mut point = Point::default();
        send(
            editor,
            EM_POSFROMCHAR,
            &mut point as *mut _ as usize,
            position,
        );
        point.x
    };
    let spaces = SAMPLE.len() - 1;
    let width = (x(spaces as isize) - x(0)) as f32 / spaces as f32;
    unsafe { DestroyWindow(editor) };
    (width > 0.0).then_some(width)
}

pub fn terminal_cell_metrics(window: Handle, font: Handle) -> (Point, bool) {
    let mut size = Point { x: 0, y: 0 };
    let mut narrowest = i32::MAX;
    with_client_dc(window, |dc| unsafe {
        let previous = SelectObject(dc, font);
        for ch in u16::from(b' ')..=u16::from(b'~') {
            let mut glyph = Point::default();
            if GetTextExtentPoint32W(dc, &ch, 1, &mut glyph) != 0 && glyph.x > 0 {
                narrowest = narrowest.min(glyph.x);
                size.x = size.x.max(glyph.x);
                size.y = size.y.max(glyph.y);
            }
        }
        if previous != 0 {
            SelectObject(dc, previous);
        }
    });
    if size.x == 0 {
        return (Point { x: 8, y: 17 }, true);
    }
    (size, size.x == narrowest)
}

pub fn fill_color(dc: Handle, rect: Rect, color: u32) {
    const DC_BRUSH: Handle = 18;
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetStockObject(id: Handle) -> Handle;
        fn SetDCBrushColor(dc: Handle, color: u32) -> u32;
    }
    unsafe {
        SetDCBrushColor(dc, color);
    }
    fill(dc, rect, unsafe { GetStockObject(DC_BRUSH) });
}

pub fn fill_rounded(dc: Handle, rect: Rect, radius: i32, color: u32) {
    let (width, height) = (rect.width(), rect.height());
    if width == 0 || height == 0 {
        return;
    }
    let radius = radius.clamp(0, width.min(height) / 2);
    if radius == 0 {
        fill_color(dc, rect, color);
        return;
    }
    thread_local! {
        static CORNERS: RefCell<HashMap<(i32, u32), AlphaBitmap>> = RefCell::new(HashMap::new());
    }
    // Reuse a small disk for all four corners and fill the straight area in GDI.
    let drawn = CORNERS.with_borrow_mut(|corners| {
        let key = (radius, color);
        if !corners.contains_key(&key) {
            let Some(bitmap) = rounded_corners(radius, color) else {
                return false;
            };
            if corners.len() >= 96 {
                corners.clear();
            }
            corners.insert(key, bitmap);
        }
        corners[&key].with_source(dc, |source| {
            for (x, sx) in [(rect.left, 0), (rect.right - radius, radius)] {
                for (y, sy) in [(rect.top, 0), (rect.bottom - radius, radius)] {
                    blend_pixels(
                        dc,
                        Rect::from_size(x, y, radius, radius),
                        source,
                        Rect::from_size(sx, sy, radius, radius),
                        255,
                    );
                }
            }
        })
    });
    if drawn {
        fill_color(
            dc,
            Rect {
                left: rect.left + radius,
                right: rect.right - radius,
                ..rect
            },
            color,
        );
        for x in [rect.left, rect.right - radius] {
            fill_color(
                dc,
                Rect::from_size(x, rect.top + radius, radius, height - 2 * radius),
                color,
            );
        }
    } else {
        fill_color(dc, rect, color);
    }
}

fn vector_ink(color: u32) -> tiny_skia::Paint<'static> {
    let mut ink = tiny_skia::Paint::default();
    ink.set_color_rgba8(color as u8, (color >> 8) as u8, (color >> 16) as u8, 255);
    ink
}

fn rounded_corners(radius: i32, color: u32) -> Option<AlphaBitmap> {
    let side = (2 * radius) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(side, side)?;
    let radius = radius as f32;
    let circle = tiny_skia::PathBuilder::from_circle(radius, radius, radius)?;
    pixmap.fill_path(
        &circle,
        &vector_ink(color),
        tiny_skia::FillRule::Winding,
        tiny_skia::Transform::identity(),
        None,
    );
    AlphaBitmap::from_pixmap(pixmap).ok()
}

pub fn stroke_line(dc: Handle, start: Point, end: Point, color: u32) {
    if start.x != end.x && start.y != end.y {
        stroke_polyline(dc, [start, end], color);
        return;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetStockObject(id: Handle) -> Handle;
        fn SetDCPenColor(dc: Handle, color: u32) -> u32;
        fn MoveToEx(dc: Handle, x: i32, y: i32, previous: *mut Point) -> i32;
        fn LineTo(dc: Handle, x: i32, y: i32) -> i32;
    }
    unsafe {
        let previous = SelectObject(dc, GetStockObject(19)); // DC_PEN
        SetDCPenColor(dc, color);
        MoveToEx(dc, start.x, start.y, null_mut());
        LineTo(dc, end.x, end.y);
        SelectObject(dc, previous);
    }
}

pub fn stroke_polyline(dc: Handle, points: impl IntoIterator<Item = Point>, color: u32) {
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetClipBox(dc: Handle, rect: *mut Rect) -> i32;
    }
    let mut points = points.into_iter();
    let Some(first) = points.next() else {
        return;
    };
    let mut path = tiny_skia::PathBuilder::new();
    path.move_to(first.x as f32 + 0.5, first.y as f32 + 0.5);
    for point in points {
        path.line_to(point.x as f32 + 0.5, point.y as f32 + 0.5);
    }
    let Some(path) = path.finish() else {
        return;
    };
    let stroke = tiny_skia::Stroke {
        line_join: tiny_skia::LineJoin::Round,
        ..Default::default()
    };
    let Some(outline) = path.stroke(&stroke, 1.0) else {
        return;
    };
    let mut clip = Rect::default();
    if unsafe { GetClipBox(dc, &mut clip) } < 2 {
        return;
    }
    let bounds = outline.bounds();
    let area = Rect {
        left: clip.left.max(bounds.left().floor() as i32),
        top: clip.top.max(bounds.top().floor() as i32),
        right: clip.right.min(bounds.right().ceil() as i32),
        bottom: clip.bottom.min(bounds.bottom().ceil() as i32),
    };
    let Some(mut pixmap) = tiny_skia::Pixmap::new(area.width() as u32, area.height() as u32) else {
        return;
    };
    pixmap.fill_path(
        &outline,
        &vector_ink(color),
        tiny_skia::FillRule::Winding,
        tiny_skia::Transform::from_translate(-area.left as f32, -area.top as f32),
        None,
    );
    if let Ok(bitmap) = AlphaBitmap::from_pixmap(pixmap) {
        bitmap.draw(dc, area);
    }
}

pub fn clipboard_text(window: Handle) -> Option<String> {
    unsafe {
        if OpenClipboard(window) == 0 {
            return None;
        }
        let memory = GetClipboardData(13);
        let result = if memory != 0 {
            let data: *const u16 = GlobalLock(memory).cast();
            if data.is_null() {
                None
            } else {
                let count = (GlobalSize(memory) / 2).min(128 * 1024);
                let units = std::slice::from_raw_parts(data, count);
                let end = units.iter().position(|&ch| ch == 0).unwrap_or(count);
                let value = String::from_utf16_lossy(&units[..end]);
                GlobalUnlock(memory);
                Some(value)
            }
        } else {
            None
        };
        CloseClipboard();
        result
    }
}

pub enum ClipboardImage {
    Png(Vec<u8>),
    Dib(Vec<u8>),
}

pub fn clipboard_image(window: Handle) -> Option<ClipboardImage> {
    const CF_DIB: u32 = 8;
    const CF_DIBV5: u32 = 17;
    unsafe {
        if OpenClipboard(window) == 0 {
            return None;
        }
        let png = RegisterClipboardFormatW(wide("PNG").as_ptr());
        let read = |format| {
            let memory = GetClipboardData(format);
            if memory == 0 {
                return None;
            }
            let size = GlobalSize(memory);
            if size == 0 || size > 64 * 1024 * 1024 {
                return None;
            }
            let data: *const u8 = GlobalLock(memory).cast();
            if data.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(data, size).to_vec();
            GlobalUnlock(memory);
            Some(bytes)
        };
        let image = (png != 0)
            .then(|| read(png))
            .flatten()
            .map(ClipboardImage::Png)
            .or_else(|| {
                read(CF_DIBV5)
                    .or_else(|| read(CF_DIB))
                    .map(ClipboardImage::Dib)
            });
        CloseClipboard();
        image
    }
}

pub fn copy_text(window: Handle, text: &str) {
    let _ = try_copy_text(window, text);
}

pub fn try_copy_text(window: Handle, text: &str) -> bool {
    let text = wide(text);
    unsafe {
        if OpenClipboard(window) == 0 {
            return false;
        }
        let memory = GlobalAlloc(2, text.len() * 2);
        let mut saved = false;
        if memory != 0 {
            let data: *mut u16 = GlobalLock(memory).cast();
            if !data.is_null() {
                data.copy_from_nonoverlapping(text.as_ptr(), text.len());
                GlobalUnlock(memory);
                saved = EmptyClipboard() != 0 && SetClipboardData(13, memory) != 0;
            }
            if !saved {
                GlobalFree(memory);
            }
        }
        CloseClipboard();
        saved
    }
}
pub fn set_font(window: Handle, font: Handle) {
    send(window, 0x0030, font as usize, 1);
}
pub fn draw_label(dc: Handle, rect: Rect, text: &str, font: Handle, color: u32, center: bool) {
    let text = wide(text);
    let flags = 0x0004 | 0x0020 | 0x0800 | 0x8000 | if center { 1 } else { 0 };
    draw_wide_label(dc, rect, &text[..text.len() - 1], font, color, flags);
}

pub fn draw_terminal_text(dc: Handle, rect: Rect, text: &str, font: Handle, color: u32) {
    let text: Vec<_> = text.encode_utf16().collect();
    draw_wide_label(dc, rect, &text, font, color, 0x0004 | 0x0020 | 0x0800);
}

pub fn wrapped_text_height(window: Handle, text: &str, font: Handle, width: i32) -> i32 {
    let text = wide(text);
    let mut rect = Rect::from_size(0, 0, width, 0);
    with_client_dc(window, |dc| unsafe {
        let previous = SelectObject(dc, font);
        DrawTextW(
            dc,
            text.as_ptr(),
            (text.len() - 1) as i32,
            &mut rect,
            0x0010 | 0x0400 | 0x0800,
        );
        if previous != 0 {
            SelectObject(dc, previous);
        }
    });
    rect.height()
}

pub fn text_width(dc: Handle, text: &str, font: Handle) -> i32 {
    let text = wide(text);
    let mut size = Point::default();
    unsafe {
        let previous = SelectObject(dc, font);
        GetTextExtentPoint32W(dc, text.as_ptr(), (text.len() - 1) as i32, &mut size);
        if previous != 0 {
            SelectObject(dc, previous);
        }
    }
    size.x
}

fn draw_wide_label(dc: Handle, mut rect: Rect, text: &[u16], font: Handle, color: u32, flags: u32) {
    unsafe {
        let before = SelectObject(dc, font);
        SetBkMode(dc, 1);
        SetTextColor(dc, color);
        DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut rect, flags);
        if before != 0 {
            SelectObject(dc, before);
        }
    }
}

pub fn draw_line_number(dc: Handle, rect: Rect, mut number: usize, font: Handle, color: u32) {
    let mut digits = [0u16; 20];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' as u16 + (number % 10) as u16;
        number /= 10;
        if number == 0 {
            break;
        }
    }
    // DT_RIGHT | DT_VCENTER | DT_SINGLELINE
    draw_wide_label(dc, rect, &digits[start..], font, color, 0x26);
}
pub fn list_entry(list: Handle, label: &str, data: usize) {
    let label = wide(label);
    let index = send(list, LB_ADDSTRING, 0, label.as_ptr() as isize);
    if index >= 0 {
        send(list, LB_SETITEMDATA, index as usize, data as isize);
    }
}

pub fn insert_list_entry(list: Handle, row: usize, data: usize) -> io::Result<()> {
    let empty = [0u16];
    let index = send(list, LB_INSERTSTRING, row, empty.as_ptr() as isize);
    if index < 0 {
        return Err(io::Error::from(io::ErrorKind::OutOfMemory));
    }
    send(list, LB_SETITEMDATA, index as usize, data as isize);
    Ok(())
}

pub fn list_label(list: Handle, index: usize) -> String {
    let len = send(list, 0x018a, index, 0);
    if len < 0 {
        return String::new();
    }
    let mut label = vec![0; len as usize + 1];
    send(list, 0x0189, index, label.as_mut_ptr() as isize);
    String::from_utf16_lossy(&label[..len as usize])
}

pub fn list_at(list: Handle, packed: isize) -> Option<usize> {
    let hit = send(list, 0x01a9, 0, packed) as usize;
    if hit >> 16 != 0 {
        return None;
    }
    let index = hit & 0xffff;
    list_item_rect(list, index)
        .filter(|rect| rect.has(Point::packed(packed)))
        .map(|_| index)
}

pub fn list_item_rect(list: Handle, index: usize) -> Option<Rect> {
    let mut rect = Rect::default();
    let got = send(list, 0x0198, index, &mut rect as *mut _ as isize);
    (got >= 0).then_some(rect)
}

pub fn reveal_list_row(list: Handle, row: usize) {
    let height = bounds(list).height();
    if let Some(item) = list_item_rect(list, row)
        && (item.top < 0 || item.bottom > height)
    {
        let visible = (height / item.height().max(1)).max(1) as usize;
        let top = if item.top < 0 {
            row
        } else {
            (row + 1).saturating_sub(visible)
        };
        send(list, LB_SETTOPINDEX, top, 0);
    }
}

pub fn list_caret(list: Handle) -> Option<usize> {
    usize::try_from(send(list, LB_GETCARETINDEX, 0, 0)).ok()
}

pub fn list_select(list: Handle, row: usize) {
    let selected = list_selection(list);
    for &previous in &selected {
        if previous != row {
            send(list, LB_SETSEL, 0, previous as isize);
        }
    }
    if !selected.contains(&row) {
        list_mark(list, row);
    }
    if list_caret(list) != Some(row) {
        list_set_caret(list, row);
    }
    send(list, 0x019c, row, 0);
}

pub fn list_modified_click(list: Handle, row: usize, shift: bool, ctrl: bool) {
    if shift {
        let anchor = usize::try_from(send(list, 0x019d, 0, 0)).unwrap_or(row);
        if !ctrl {
            send(list, LB_SETSEL, 0, -1);
        }
        send(list, 0x0183, anchor.min(row), anchor.max(row) as isize);
    } else {
        let selected = send(list, 0x0187, row, 0) > 0;
        send(list, LB_SETSEL, usize::from(!selected), row as isize);
        send(list, 0x019c, row, 0);
    }
    list_set_caret(list, row);
}

pub fn list_mark(list: Handle, row: usize) {
    send(list, LB_SETSEL, 1, row as isize);
}

pub fn list_set_caret(list: Handle, row: usize) {
    send(list, LB_SETCARETINDEX, row, 0);
}

pub fn list_selection(list: Handle) -> Vec<usize> {
    let count = send(list, LB_GETSELCOUNT, 0, 0).max(0) as usize;
    if count == 0 {
        return Vec::new();
    }
    let mut rows = vec![0_i32; count];
    let count = send(list, LB_GETSELITEMS, count, rows.as_mut_ptr() as isize).max(0) as usize;
    rows.into_iter()
        .take(count)
        .filter_map(|row| usize::try_from(row).ok())
        .collect()
}

pub fn file_dialog(window: Handle, save: bool, suggestion: &OsStr) -> io::Result<Vec<PathBuf>> {
    let filter = wide(crate::i18n::text("ui.all.files"));
    file_dialog_with_format(window, save, suggestion, &filter, 1, null(), None)
}

pub fn select_file_dialog(
    window: Handle,
    folder: &std::path::Path,
    filter: &str,
) -> io::Result<Option<PathBuf>> {
    let filter = wide(filter);
    Ok(file_dialog_with_format(
        window,
        false,
        OsStr::new(""),
        &filter,
        1,
        null(),
        Some(folder),
    )?
    .into_iter()
    .next())
}

pub fn drive_roots() -> impl Iterator<Item = PathBuf> {
    let drives = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .filter(move |&letter| drives & (1 << (letter - b'A')) != 0)
        .map(|letter| PathBuf::from(format!("{}:\\", char::from(letter))))
}

pub fn save_file_dialog(
    window: Handle,
    suggestion: &OsStr,
    filter: &str,
    filter_index: u32,
    extension: &str,
) -> io::Result<Option<PathBuf>> {
    let filter = wide(filter);
    let extension = wide(extension);
    Ok(file_dialog_with_format(
        window,
        true,
        suggestion,
        &filter,
        filter_index,
        extension.as_ptr(),
        None,
    )?
    .into_iter()
    .next())
}

fn file_dialog_with_format(
    window: Handle,
    save: bool,
    suggestion: &OsStr,
    filter: &[u16],
    filter_index: u32,
    default_extension: *const u16,
    folder: Option<&std::path::Path>,
) -> io::Result<Vec<PathBuf>> {
    let mut buffer = vec![0u16; 32768];
    let suggestion = wide(suggestion);
    let amount = suggestion.len().min(buffer.len() - 1);
    buffer[..amount].copy_from_slice(&suggestion[..amount]);
    let mut info: OpenFile = unsafe { std::mem::zeroed() };
    info.size = size_of::<OpenFile>() as u32;
    info.owner = window;
    info.filter = filter.as_ptr();
    info.filter_index = filter_index;
    info.default_extension = default_extension;
    let folder_path = folder.map(wide);
    info.initial_dir = folder_path.as_ref().map_or(null(), |path| path.as_ptr());
    info.file = buffer.as_mut_ptr();
    info.max_file = buffer.len() as u32;
    info.flags = 0x00080000
        | 0x00000008
        | 0x00000800
        | if save {
            2
        } else if folder.is_some() {
            0x00001000
        } else {
            0x00001200
        };
    let success = unsafe {
        if save {
            GetSaveFileNameW(&mut info)
        } else {
            GetOpenFileNameW(&mut info)
        }
    };
    if success == 0 {
        let error = unsafe { CommDlgExtendedError() };
        return if error == 0 {
            Ok(Vec::new())
        } else {
            Err(io::Error::other(crate::i18n::message(
                "ui.file.selection.failed",
                &[format!("{:#x}", error)],
            )))
        };
    }
    let mut parts = buffer
        .split(|&ch| ch == 0)
        .take_while(|part| !part.is_empty())
        .map(OsString::from_wide);
    let Some(first) = parts.next() else {
        return Ok(Vec::new());
    };
    let path = PathBuf::from(first);
    let names: Vec<_> = parts.collect();
    Ok(if names.is_empty() {
        vec![path]
    } else {
        names.into_iter().map(|name| path.join(name)).collect()
    })
}

pub fn folder_dialog(
    window: Handle,
    initial: Option<&std::path::Path>,
    prompt: &str,
) -> io::Result<Option<PathBuf>> {
    const CLASS: Guid = Guid(
        0xdc1c5a9c,
        0xe88a,
        0x4dde,
        [0xa5, 0xa1, 0x60, 0xf8, 0x2a, 0x20, 0xae, 0xf7],
    );
    const IID: Guid = Guid(
        0xd57c7288,
        0xd4ad,
        0x4768,
        [0xbe, 2, 0x9d, 0x96, 0x95, 0x32, 0xd9, 0x60],
    );
    fn check(result: i32) -> io::Result<()> {
        if result >= 0 {
            Ok(())
        } else {
            Err(io::Error::other(crate::i18n::message(
                "ui.could.not.open.the.folder.picker",
                &[format!("{:#x}", result)],
            )))
        }
    }
    // The UI thread owns the COM apartment; release each interface and the path on that thread.
    unsafe {
        let mut dialog: *mut FileDialog = null_mut();
        check(CoCreateInstance(
            &CLASS,
            null_mut(),
            1,
            &IID,
            (&mut dialog as *mut *mut FileDialog).cast(),
        ))?;
        let api = &*(*dialog).vtable;
        let result = (|| {
            let mut flags = 0;
            check((api.get_options)(dialog, &mut flags))?;
            check((api.set_options)(dialog, flags | 0x20 | 0x40 | 0x8))?;
            check((api.set_title)(dialog, wide(prompt).as_ptr()))?;
            if let Some(path) = initial {
                let mut folder: *mut ShellItem = null_mut();
                let opened = SHCreateItemFromParsingName(
                    wide(path).as_ptr(),
                    null_mut(),
                    &SHELL_ITEM_IID,
                    &mut folder,
                );
                if opened >= 0 && !folder.is_null() {
                    (api.set_folder)(dialog, folder);
                    ((*(*folder).vtable).release)(folder);
                }
            }
            let shown = (api.show)(dialog, window);
            if shown as u32 == 0x800704c7 {
                return Ok(None);
            }
            check(shown)?;
            let mut item: *mut ShellItem = null_mut();
            check((api.get_result)(dialog, &mut item))?;
            let item_api = &*(*item).vtable;
            let mut path = null_mut();
            let got = (item_api.display_name)(item, 0x80058000, &mut path);
            (item_api.release)(item);
            check(got)?;
            let len = (0..)
                .find(|&i| *path.add(i) == 0)
                .expect("COM path is terminated");
            let name = OsString::from_wide(std::slice::from_raw_parts(path, len));
            CoTaskMemFree(path.cast());
            Ok(Some(PathBuf::from(name)))
        })();
        (api.release)(dialog);
        result
    }
}

pub fn clipboard_sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn paths_to_clipboard(window: Handle, paths: &[PathBuf]) -> io::Result<()> {
    const CF_HDROP: u32 = 15;
    fn data(format: u32, bytes: &[u8]) -> io::Result<()> {
        unsafe {
            let memory = GlobalAlloc(2, bytes.len());
            if memory != 0 {
                let dest: *mut u8 = GlobalLock(memory).cast();
                if !dest.is_null() {
                    dest.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
                    GlobalUnlock(memory);
                    if SetClipboardData(format, memory) != 0 {
                        return Ok(());
                    }
                }
                GlobalFree(memory);
            }
            Err(io::Error::last_os_error())
        }
    }
    let mut buffer: Vec<u8> = [20u32, 0, 0, 0, 1]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    for path in paths {
        buffer.extend(wide(path).into_iter().flat_map(u16::to_le_bytes));
    }
    buffer.extend_from_slice(&[0, 0]);
    unsafe {
        if OpenClipboard(window) == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = if EmptyClipboard() != 0 {
            data(CF_HDROP, &buffer)
        } else {
            Err(io::Error::last_os_error())
        };
        if result.is_ok() {
            let copy = RegisterClipboardFormatW(wide("Preferred DropEffect").as_ptr());
            if copy != 0 {
                let _ = data(copy, &1u32.to_le_bytes());
            }
        }
        CloseClipboard();
        result
    }
}

pub fn clipboard_paths(window: Handle) -> io::Result<Vec<PathBuf>> {
    unsafe {
        if OpenClipboard(window) == 0 {
            return Err(io::Error::last_os_error());
        }
        let data = GetClipboardData(15);
        let paths = if data != 0 {
            file_drop_paths(data)
        } else {
            Vec::new()
        };
        CloseClipboard();
        Ok(paths)
    }
}

pub fn dropped_files(handle: Handle) -> (Vec<PathBuf>, Option<Point>) {
    let files = file_drop_paths(handle);
    let mut point = Point::default();
    let position = (unsafe { DragQueryPoint(handle, &mut point) } != 0).then_some(point);
    unsafe {
        DragFinish(handle);
    }
    (files, position)
}

fn file_drop_paths(handle: Handle) -> Vec<PathBuf> {
    let count = unsafe { DragQueryFileW(handle, u32::MAX, null_mut(), 0) };
    (0..count)
        .map(|index| {
            let size = unsafe { DragQueryFileW(handle, index, null_mut(), 0) } + 1;
            let mut path = vec![0u16; size as usize];
            let len = unsafe { DragQueryFileW(handle, index, path.as_mut_ptr(), size) };
            PathBuf::from(OsString::from_wide(&path[..len as usize]))
        })
        .collect()
}

pub fn selection(window: Handle) -> Selection {
    let mut range = Selection::default();
    send(window, 0x0400 + 52, 0, &mut range as *mut _ as isize);
    range
}

pub fn select(window: Handle, start: i32, end: i32) {
    let range = Selection { start, end };
    send(window, 0x0400 + 55, 0, &range as *const _ as isize);
}

pub fn set_editor_text(window: Handle, text: &str) {
    title(window, &text.replace('\n', "\r\n"));
}

pub fn set_editor_rtf(window: Handle, rtf: &str) -> io::Result<()> {
    #[repr(C, packed(4))]
    struct EditStream {
        cookie: usize,
        error: u32,
        read: unsafe extern "system" fn(usize, *mut u8, i32, *mut i32) -> u32,
    }
    unsafe extern "system" fn read(
        cookie: usize,
        buffer: *mut u8,
        size: i32,
        written: *mut i32,
    ) -> u32 {
        let remaining = unsafe { &mut *(cookie as *mut &[u8]) };
        let (chunk, rest) = remaining.split_at(remaining.len().min(size.max(0) as usize));
        unsafe {
            if !chunk.is_empty() {
                std::ptr::copy_nonoverlapping(chunk.as_ptr(), buffer, chunk.len());
            }
            *written = chunk.len() as i32;
        }
        *remaining = rest;
        0
    }
    let mut remaining = rtf.as_bytes();
    let mut stream = EditStream {
        cookie: &mut remaining as *mut &[u8] as usize,
        error: 0,
        read,
    };
    send(window, 0x0400 + 73, 2, &mut stream as *mut _ as isize); // EM_STREAMIN, SF_RTF
    match stream.error {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

pub fn editor_size(window: Handle) -> usize {
    let length = TextLength {
        flags: 2 | 8,
        codepage: 1200,
    };
    send(window, 0x0400 + 95, &length as *const _ as usize, 0).max(0) as usize
}

pub fn editor_utf16(window: Handle) -> Vec<u16> {
    editor_utf16_with_flags(window, 0)
}

pub fn editor_raw_utf16(window: Handle) -> Vec<u16> {
    editor_utf16_with_flags(window, 4) // GT_RAWTEXT preserves positions across tables.
}

#[cfg(test)]
pub fn editor_visible_text(window: Handle) -> String {
    String::from_utf16_lossy(&editor_utf16_with_flags(window, 8)) // GT_NOHIDDENTEXT
}

fn editor_utf16_with_flags(window: Handle, flags: u32) -> Vec<u16> {
    let count = editor_size(window) + 1;
    let mut bytes = vec![0u16; count];
    let info = GetText {
        bytes: (count * 2) as u32,
        flags,
        codepage: 1200,
        default: null(),
        used: null_mut(),
    };
    let written = send(
        window,
        0x0400 + 94,
        &info as *const _ as usize,
        bytes.as_mut_ptr() as isize,
    )
    .max(0) as usize;
    bytes.truncate(written.min(count));
    bytes
}

pub fn editor_text(window: Handle) -> String {
    String::from_utf16_lossy(&editor_utf16(window)).replace('\r', "\n")
}

pub fn replace_selection(window: Handle, value: &str) {
    let value = wide(value.replace('\n', "\r\n"));
    send(window, 0x00c2, 1, value.as_ptr() as isize);
}

pub fn char_format(
    window: Handle,
    scope: usize,
    color: u32,
    background: Option<u32>,
    font: Option<(&str, i32)>,
) {
    let mut spec: CharFormat = unsafe { zeroed() };
    spec.size = size_of::<CharFormat>() as u32;
    spec.mask = 0x40000000;
    spec.color = color;
    spec.charset = 1;
    if let Some(background) = background {
        spec.mask |= 0x04000000; // CFM_BACKCOLOR
        spec.background = background;
    }
    if let Some((name, points)) = font {
        spec.mask |= 0xa0000000;
        spec.height = points * 20;
        for (slot, unit) in spec.face.iter_mut().take(31).zip(name.encode_utf16()) {
            *slot = unit;
        }
    }
    send(
        window,
        0x0400 + 68,
        scope | 0x20,
        &spec as *const _ as isize,
    );
}

#[cfg(test)]
pub fn selection_foreground(window: Handle) -> u32 {
    selection_colors(window).0
}

#[cfg(test)]
pub fn selection_colors(window: Handle) -> (u32, u32) {
    let mut format: CharFormat = unsafe { zeroed() };
    format.size = size_of::<CharFormat>() as u32;
    send(window, 0x0400 + 58, 1, &mut format as *mut _ as isize);
    (format.color, format.background)
}

fn text_document(window: Handle) -> Option<*mut TextDocument> {
    const IID: Guid = Guid(
        0x8cc497c0,
        0xa1df,
        0x11ce,
        [0x80, 0x98, 0, 0xaa, 0, 0x47, 0xbe, 0x5d],
    );
    editor_interface(window, &IID)
}

fn editor_interface<T>(window: Handle, iid: &Guid) -> Option<*mut T> {
    let mut rich: *mut Unknown = null_mut();
    send(window, 0x0400 + 60, 0, &mut rich as *mut _ as isize);
    if rich.is_null() {
        return None;
    }
    unsafe {
        let mut interface = null_mut();
        let rich_table = &*(*rich).vtable;
        let queried = (rich_table.query)(rich, iid, &mut interface);
        (rich_table.release)(rich);
        (queried >= 0 && !interface.is_null()).then_some(interface.cast())
    }
}

unsafe fn tom_range(document: *mut TextDocument, position: i32) -> Option<*mut TomRange> {
    let mut range = null_mut();
    let status = unsafe { ((*(*document).vtable).range)(document, position, position, &mut range) };
    (status == 0 && !range.is_null()).then_some(range)
}

unsafe fn anchored_range(document: *mut TextDocument, start: i32, end: i32) -> Option<TextAnchor> {
    let range = unsafe { tom_range(document, start)? };
    let anchor = TextAnchor(range);
    (unsafe { ((*(*range).vtable).set_range)(range, start, end) } >= 0).then_some(anchor)
}

pub fn anchor_text(window: Handle, start: i32, end: i32) -> Option<TextAnchor> {
    let document = text_document(window)?;
    unsafe {
        let anchor = anchored_range(document, start, end);
        ((*(*document).vtable).release)(document);
        anchor
    }
}

pub fn editor_paragraph(window: Handle, position: i32) -> Option<(usize, i32)> {
    const TOM_PARAGRAPH: i32 = 4;
    const TOM_MOVE: i32 = 0;
    let document = text_document(window)?;
    unsafe {
        let range = tom_range(document, position);
        ((*(*document).vtable).release)(document);
        let range = range?;
        let table = &*(*range).vtable;
        let mut index = 0;
        let mut start = 0;
        let ok = (table.get_index)(range, TOM_PARAGRAPH, &mut index) == 0 && index > 0 && {
            let moved = (table.set_index)(range, TOM_PARAGRAPH, index, TOM_MOVE);
            // Rich Edit returns S_FALSE when the range is already at the paragraph start.
            (table.get_start)(range, &mut start) == 0
                && start <= position
                && (moved == 0
                    || moved == 1
                        && start == position
                        && (start == 0 || editor_line_break_before(window, start)))
        };
        (table.release)(range);
        ok.then(|| (index as usize - 1, start))
    }
}

pub fn editor_paragraph_range(window: Handle, position: i32) -> Option<Selection> {
    const TOM_PARAGRAPH: i32 = 4;
    const TOM_MOVE: i32 = 0;
    let (index, start) = editor_paragraph(window, position)?;
    let document = text_document(window)?;
    let end = editor_size(window) as i32;
    unsafe {
        let range = tom_range(document, position);
        ((*(*document).vtable).release)(document);
        let range = range?;
        let table = &*(*range).vtable;
        let mut next = end;
        if (table.set_index)(range, TOM_PARAGRAPH, index as i32 + 2, TOM_MOVE) == 0 {
            (table.get_start)(range, &mut next);
        }
        (table.release)(range);
        Some(Selection {
            start,
            end: next.clamp(position, end),
        })
    }
}

pub fn pause_formatting(window: Handle) -> Option<FormattingPause> {
    let doc = text_document(window)?;
    unsafe {
        let table = &*(*doc).vtable;
        if (table.undo)(doc, -9999995, null_mut()) < 0 {
            (table.release)(doc);
            return None;
        }
        let frozen = (table.freeze)(doc, &mut 0) == 0;
        Some(FormattingPause {
            document: doc,
            frozen,
        })
    }
}
