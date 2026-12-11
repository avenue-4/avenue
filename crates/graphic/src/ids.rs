//! COM identifiers of the Graphic module. They are signed 32-bit values kept as the same bit patterns in `u32`.
//! Each constant names the function or table it was taken from, so it can be checked against the reference sources.

// ---------------------------------------------------------------------------
// COM directors (GetDirectorID)
// ---------------------------------------------------------------------------

pub const DIRECTOR_GZDRAW: u32 = 187607353;
/// `cFontCOMDirector::GetDirectorID`
pub const DIRECTOR_FONT: u32 = 1520700371;
pub const DIRECTOR_GZGRAPHIC: u32 = 611029370;
/// Director ID of the platform-specific child director.
pub const DIRECTOR_GZGRAPHIC_PLATFORM: u32 = 1147900559;

// ---------------------------------------------------------------------------
// Class IDs (COM_c*CLSID and the literals passed to AddCls)
// ---------------------------------------------------------------------------

/// `COM_BufferCLSID` → -999238875
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const CLSID_GZBUFFER: u32 = -999238875i32 as u32;
/// `COM_DrawSystemCLSID` → -1423006806
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const CLSID_GZDRAWSYSTEM: u32 = -1423006806i32 as u32;
/// `COM_DrawContextCLSID` → 182858254
pub const CLSID_GZDRAWCONTEXT: u32 = 182858254;
/// `COM_DrawFontRendererCLSID` → -1959635463
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const CLSID_GZDRAWFONTRENDERER: u32 = -1959635463i32 as u32;
/// `COM_DrawContextAsBufferCLSID` → -1422914784
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const CLSID_GZDRAWCONTEXTASBUFFER: u32 = -1422914784i32 as u32;

/// cFontCOMDirector ctor: AddCls(543635808, `CreateFontSys`)
pub const CLSID_GZFONTSYS: u32 = 543635808;
/// cFontCOMDirector ctor: AddCls(446956716, `CreateFontA`)
pub const CLSID_GZFONT: u32 = 446956716;
/// cFontCOMDirector ctor: AddCls(147694347, `CreateBufferFontRenderer`)
pub const CLSID_GZBUFFERFONTRENDERER: u32 = 147694347;

/// Class ID registered for the alpha-blit object factory when the graphic director is constructed.
pub const CLSID_GZALPHABLT: u32 = 1663435617;
/// GraphicWin32COMDirector ctor: AddCls(-1533439188, `CreateGraphicSystemW32`)
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const CLSID_GZGRAPHICSYSTEM_PLATFORM: u32 = -1533439188i32 as u32;
/// GraphicWin32COMDirector ctor: AddCls(1147120571, `CreateCanvasW32`)
pub const CLSID_GZCANVAS_PLATFORM: u32 = 1147120571;

// ---------------------------------------------------------------------------
// Interface IDs (the interface lookup switch cases)
// ---------------------------------------------------------------------------

/// Object, accepted by every object.
pub const IID_IGZUNKNOWN: u32 = 1;
/// SystemServiceInterface: the IID every director's `OnStart` asks for before
/// handing the object to the framework.
pub const IID_IGZSYSTEMSERVICE: u32 = 679458455;

/// Interface ID for the base buffer interface.
pub const IID_IGZBUFFER: u32 = 544416128;
/// Interface ID for the buffer's second base interface, the shade-colour interface that provides `SetShadeColor` and `GetShadeColor`.
pub const IID_IGZBUFFER_SHADE: u32 = 2262248279;

/// Interface ID for the screen-buffer interface, found at offset `0x60` inside the screen buffer object.
/// The `SimGL` engine factory requests it from every target.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const IID_IGZSCREENBUFFER: u32 = -485929528i32 as u32;

/// Interface ID for the second graphic-system interface, which exposes `GetGDriver`, `SetUIRenderingMode` and `IsPageFlippingEnabled`.
/// Pixel-format detection and the `SimGL` engine reach the graphic system through this interface.
pub const IID_IGZGRAPHICSYSTEM2: u32 = 3296425084;
/// Interface ID for another base interface of the graphic system.
pub const IID_GZGRAPHICSYSTEM_A: u32 = 3918212951;
pub const IID_GZGRAPHICSYSTEM_B: u32 = 7546940;
pub const IID_GZGRAPHICSYSTEM_C: u32 = 66732223;
/// Interface ID for the platform base interface of the graphic system.
pub const IID_GZGRAPHICSYSTEM_PLATFORM: u32 = 1523731510;

// ---------------------------------------------------------------------------
// System services (SystemService ctor arguments)
// ---------------------------------------------------------------------------

/// Service ID for the graphic system, registered as a system service with the parameter `1500000`.
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const SERVICE_GZGRAPHICSYSTEM: u32 = -1005190564i32 as u32;
pub const PRIORITY_GZGRAPHICSYSTEM: i32 = 1500000;
/// DrawContextRenderToSimGL ctor: GetSystemService(-349264949, 1261347763)
/// (SysServPtr<DrawSystemInterface, 1261347763, 3945702347>).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const SERVICE_GZDRAWSYSTEM: u32 = -349264949i32 as u32;
pub const IID_IGZDRAWSYSTEM: u32 = 1261347763;
