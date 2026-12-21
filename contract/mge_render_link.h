#pragma once

// The render link: the packets and the numbers of the ports of nirender.dll (the client). The
// plugin is its own host (`src/own_host.rs`) and gives the packets to it and to the stream
// directly, with no table of functions between them. (The d3d8.dll of MGE XE was the host on
// Direct3D 9 before, through a table `MgeRenderLinkHostV1` that MGE_RenderLinkConnect gave.)
// MGE XE's d3d8.dll reads the scene packet MgeLinkSceneV2 (MGE_StreamSceneBegin) and the
// numbers it names; the stream's records carry the others.
//
// The client knows what the game draws: the scene and the object of the D3D8 calls that
// follow. The host does not have to infer these facts from the calls.
//
// `src/link.rs` has the same structs for Rust; `tools/check_contract.py` compares the two.
//
// Rules:
// - The plugin is 32-bit. A pointer and a `uint32_t` have the same size.
// - An address of a game object is a `uint32_t`. The host must not keep it after the scene.
// - Each struct starts with its size. A new version adds members at the end.
// - Every function is `__cdecl` and runs on the render thread of the game.
// - A pointer in a packet is valid only until the function returns.

#include <stdint.h>

// The calls of the link (stream records CALL). `args` is an array of words. The result is the
// HRESULT of D3D8. The calls of a frame and of a scene, of buffers, of resources and of
// targets go to the host while the link is on (nirender src/link_client.rs, `linkOn`).
// The device is lost or not: no arguments. The result is the answer of the device.
#define MGE_LINK_CALL_TEST_DEVICE 1u
// No arguments.
#define MGE_LINK_CALL_BEGIN_SCENE 2u
#define MGE_LINK_CALL_END_SCENE 3u
// Clears the target: number of rectangles, address of the rectangles, flags, colour, depth
// (the bits of a float), stencil.
#define MGE_LINK_CALL_CLEAR 4u
// The address of a D3DVIEWPORT8.
#define MGE_LINK_CALL_VIEWPORT 5u
// Shows the frame: source rectangle, target rectangle, window, dirty region.
#define MGE_LINK_CALL_PRESENT 6u
// The render target and the depth buffer, as the D3D8 surface pointers of the game.
#define MGE_LINK_CALL_RENDER_TARGET 7u
// Makes a vertex buffer: length in bytes, usage, vertex format, pool, address for the
// handle. In this version the handle is a D3D8 buffer pointer with one reference.
#define MGE_LINK_CALL_CREATE_VERTEX_BUFFER 8u
// Makes an index buffer: length in bytes, usage, index format, pool, address for the handle.
#define MGE_LINK_CALL_CREATE_INDEX_BUFFER 9u
// The calls on a resource. The first argument is its handle. In this version a handle is a
// D3D8 interface pointer, and each call has the arguments and the result of the D3D8 method.
// One more reference, and one less. The result is the new count.
#define MGE_LINK_CALL_ADD_REF 10u
#define MGE_LINK_CALL_RELEASE 11u
// A vertex or index buffer: offset, size, address for the data pointer, flags.
#define MGE_LINK_CALL_BUFFER_LOCK 12u
#define MGE_LINK_CALL_BUFFER_UNLOCK 13u
// The address of the description of the buffer.
#define MGE_LINK_CALL_BUFFER_DESCRIPTION 14u
// A texture: level, address for the handle of the surface.
#define MGE_LINK_CALL_TEXTURE_LEVEL 15u
// A cube texture: face, level, address for the handle of the surface.
#define MGE_LINK_CALL_CUBE_FACE 16u
// A surface: the address of its description.
#define MGE_LINK_CALL_SURFACE_DESCRIPTION 17u
// A surface: address of the D3DLOCKED_RECT, address of the rectangle, flags.
#define MGE_LINK_CALL_SURFACE_LOCK 18u
#define MGE_LINK_CALL_SURFACE_UNLOCK 19u
// The calls of targets. Each has the arguments of the D3D8 method of the same name, without
// the device.
// Width, height, levels, usage, format, pool, address for the handle.
#define MGE_LINK_CALL_CREATE_TEXTURE 20u
// Width, height, format, multisample type, address for the handle.
#define MGE_LINK_CALL_CREATE_DEPTH_BUFFER 21u
// Width, height, format, address for the handle: a surface in memory, for a pixel read.
#define MGE_LINK_CALL_CREATE_IMAGE_SURFACE 22u
// Source surface, address of the rectangles, their number, target surface, address of the
// points.
#define MGE_LINK_CALL_COPY_PIXELS 23u
// Address for the handle of the current render target, with one more reference.
#define MGE_LINK_CALL_GET_RENDER_TARGET 24u
// Address for the handle of the current depth buffer, with one more reference.
#define MGE_LINK_CALL_GET_DEPTH_BUFFER 25u
// The number of bytes of managed resources to drop.
#define MGE_LINK_CALL_DISCARD_BYTES 26u

// The commands (stream records COMMAND). A command is device state, taken at once, in the
// order of the client. The values are those of D3D8. Only MGE_LINK_COMMAND_TRANSFORM goes into
// the stream; the others name device calls that go nowhere while the link is on.
// A render state: a is the state, b the value.
#define MGE_LINK_COMMAND_RENDER_STATE 1u
// A texture stage state: a is the stage, b the state, c the value.
#define MGE_LINK_COMMAND_STAGE_STATE 2u
// A transform: a is the D3D8 transform state, b the address of 16 floats. The ports of the
// client send the view and the projection so; other code can send each transform so.
#define MGE_LINK_COMMAND_TRANSFORM 3u
// A draw with the index buffer: a is the address of 5 words: primitive type, least index,
// number of vertices, first index, number of primitives.
#define MGE_LINK_COMMAND_DRAW_INDEXED 4u
// A draw without an index buffer: a is the address of 3 words: primitive type, first
// vertex, number of primitives.
#define MGE_LINK_COMMAND_DRAW 5u

// Scene kinds. A scene is the time between BeginPaint and EndPaint of the renderer.
#define MGE_LINK_SCENE_OTHER 0u
// The world camera on the world scene graph: the sky, then the opaque world.
#define MGE_LINK_SCENE_WORLD 1u
// The world camera with a culled root: only the sorted queue.
#define MGE_LINK_SCENE_SORTED_ALPHA 2u
// The world camera on the water plane, with the sorted queue.
#define MGE_LINK_SCENE_WATER 3u
// The shadow camera: a pass of the stencil volumes.
#define MGE_LINK_SCENE_SHADOW_VOLUME 4u
// The shadow camera: the redraw of the shadow casters.
#define MGE_LINK_SCENE_SHADOW_CASTERS 5u
// The arm camera: first person and sun glare.
#define MGE_LINK_SCENE_FIRST_PERSON 6u
#define MGE_LINK_SCENE_UI 7u
#define MGE_LINK_SCENE_RACE_MENU_HEAD 8u
// The splash camera: load screens and the main menu background.
#define MGE_LINK_SCENE_SPLASH 9u
#define MGE_LINK_SCENE_CHARACTER_PREVIEW 10u
#define MGE_LINK_SCENE_LOCAL_MAP 11u
#define MGE_LINK_SCENE_WATER_REFLECTION 12u

// Draw kinds.
#define MGE_LINK_DRAW_SHAPE 1u
#define MGE_LINK_DRAW_STRIPS 2u
#define MGE_LINK_DRAW_POINTS 3u
#define MGE_LINK_DRAW_LINES 4u
#define MGE_LINK_DRAW_SCREEN_POLYGON 5u

// Classes of the object of a draw.
#define MGE_LINK_CLASS_UNKNOWN 0u
#define MGE_LINK_CLASS_SKY_DOME 1u
#define MGE_LINK_CLASS_SKY_NIGHT 2u
#define MGE_LINK_CLASS_SKY_CLOUDS 3u
#define MGE_LINK_CLASS_SKY_SUN 4u
#define MGE_LINK_CLASS_SKY_MOON 5u
#define MGE_LINK_CLASS_SKY_MOON_SHADOW 6u
// Below the sky root, but none of the known parts.
#define MGE_LINK_CLASS_SKY_OTHER 7u
#define MGE_LINK_CLASS_SUN_GLARE 8u
#define MGE_LINK_CLASS_WEATHER_PARTICLES 9u
#define MGE_LINK_CLASS_WATER_PLANE 10u
#define MGE_LINK_CLASS_LANDSCAPE 11u
#define MGE_LINK_CLASS_OBJECT 12u
#define MGE_LINK_CLASS_SHADOW_VOLUME 13u
#define MGE_LINK_CLASS_SHADOW_OVERLAY 14u
#define MGE_LINK_CLASS_FIRST_PERSON 15u
#define MGE_LINK_CLASS_UI 16u
// A ripple shape of the game. The ripple node is below the water plane node.
#define MGE_LINK_CLASS_WATER_RIPPLE 17u

// Flags of a scene packet.
// `cameraOrigin` is valid: the camera is the world camera or the first-person camera.
#define MGE_LINK_SCENE_HAS_CAMERA_ORIGIN 0x00000001u
// The player is in an interior cell. A renderer draws no distant land then.
#define MGE_LINK_SCENE_INTERIOR 0x00000002u
// The game hides the sky: the application culled the sky root (`WeatherController`
// 0x440870: an interior cell that does not behave like an exterior, or the console command
// ToggleSky), or there is no sky root. The world scene has no sky draw then. An interior
// cell can show the sky and an exterior can hide it, so this is not the interior flag.
#define MGE_LINK_SCENE_SKY_HIDDEN 0x00000004u
// The renderer's target at BeginPaint is the back buffer: the target that the device has
// (`NiDX8Renderer::currentRenderTarget`), not the one that SetRenderTarget asked for. A
// SetRenderTarget while a scene is open is refused, so `renderTarget` can name a texture
// that is not the target.
#define MGE_LINK_SCENE_BACK_BUFFER 0x00000008u
// The game draws the world in wireframe: the shared wireframe property of `TES3Game` (+0xB0)
// is on (the console command ToggleWireframe). A renderer draws its own parts in lines then.
#define MGE_LINK_SCENE_WIREFRAME 0x00000010u

// Bits of `repeatWalk` of a scene (stream format 7).
// The bits that hold the slot of the first scene of the key plus 1, for a scene that repeats
// its key in the same flush (it has a second slot); 0 for any other scene.
#define MGE_LINK_SCENE_REPEAT_MASK 0x000000FFu
// The plugin walks this scene's root with its world walk, so an EVENT_WORLD_WALK follows in
// the scene. Without the bit, no such event follows.
#define MGE_LINK_SCENE_WALK_DUE 0x00000100u

// Bits of `mgeFlags` of a scene (stream format 10).
// MGE XE gives the scene's draws the fog colour `mgeFogColor` (the scattering of the sky).
#define MGE_LINK_SCENE_MGE_FOG_COLOR 0x00000001u

// Flags of a texture description.
// The game can change the pixels of the texture later.
#define MGE_LINK_TEXTURE_DYNAMIC 0x00000001u
// The texture is a normal map of a PBR pack.
#define MGE_LINK_TEXTURE_NORMAL_MAP 0x00000002u
// The texture is a spec map of a PBR pack.
#define MGE_LINK_TEXTURE_SPEC_MAP 0x00000004u

// Flags of a draw.
// The draw comes from the sorted queue of the accumulator.
#define MGE_LINK_DRAW_FROM_SORTED_QUEUE 0x00000001u
#define MGE_LINK_DRAW_SKINNED 0x00000002u

// Light types, as NiLight::GetType gives them.
#define MGE_LINK_LIGHT_AMBIENT 0u
#define MGE_LINK_LIGHT_DIRECTIONAL 1u
#define MGE_LINK_LIGHT_POINT 2u
#define MGE_LINK_LIGHT_SPOT 3u
// Not a type of NiLight::GetType: the directional light that is the sun light of the game.
// In an interior the same light is the light of the cell. A directional light that is part
// of a mesh has the type MGE_LINK_LIGHT_DIRECTIONAL.
#define MGE_LINK_LIGHT_SUN 4u

// Frame events (stream records EVENT), with two words `a` and `b`.
// ClearBuffer. a: flags (1 colour, 2 stencil, 4 depth). b: 0.
#define MGE_LINK_EVENT_CLEAR 1u
// SetRenderTarget. a: the NiRenderedTexture, or 0 for the back buffer. b: 0.
#define MGE_LINK_EVENT_SET_TARGET 2u
// SwapBuffers: the end of the frame. a: 0. b: 0.
#define MGE_LINK_EVENT_SWAP 3u
// The walk of the world camera's root left the sky root: the world of the frame starts here.
// a: 0. b: 0. (nirender src/world_walk.rs)
#define MGE_LINK_EVENT_WORLD_WALK 4u
// The engine drew the main sorted queue of the Click: the end of its flush (MWSE's event
// MWSE_NATIVE_EVENT_ACCUMULATOR_FINISHED). a: 0. b: 0. (nirender src/queue_flush.rs)
#define MGE_LINK_EVENT_QUEUE_FLUSHED 5u
// A view slot is free again: its bit goes from every instance. a: the slot. b: 0. It comes after
// the record at which the slot's last items run (a flush's record or FRAME_END) and before the
// slot's reuse: after FRAME_END (60 frames with no scene, a second slot, a destroyed target),
// after a flush's record (a second slot, a destroyed target), before the scene of a key that
// takes the slot back, and in a target's destructor for a slot whose items ran.
// (nirender src/view_slots.rs)
#define MGE_LINK_EVENT_VIEW_RETIRE 6u
// Every view slot is open or used since the last flush: the host runs the frame's work so far,
// as for a read of pixels. a: 0. b: 0. (nirender src/view_slots.rs)
#define MGE_LINK_EVENT_FLUSH 7u
// The mod's options of a view changed (mge.camera.setViewOptions), as a scene of the view in the
// slot opens. a: the slot. b: the parts, a bit set of MGE_VIEW_PART_* (MGEApi.h ViewPart): 1 land,
// 2 statics, 4 grass, 8 water, 16 shaders, 32 glows. Written at the change only; a retired slot
// has none. (nirender src/view_options.rs)
#define MGE_LINK_EVENT_VIEW_OPTIONS 8u

// The scene packet of the first contract, kept as it was: MgeLinkSceneV2 has its fields at the
// same places.
typedef struct MgeLinkSceneV1 {
    uint32_t structSize;
    // MGE_LINK_SCENE_*
    uint32_t kind;
    // The NiCamera of BeginPaint.
    uint32_t camera;
    // The scene graph root of the camera.
    uint32_t sceneRoot;
    // The NiRenderedTexture that is the target, or 0 for the back buffer.
    uint32_t renderTarget;
    // MGE_LINK_SCENE_HAS_*
    uint32_t flags;
    // The exact position of the camera in the world space of the game. A world matrix that
    // is relative to the camera has its translation relative to this point. Valid with
    // MGE_LINK_SCENE_HAS_CAMERA_ORIGIN.
    double cameraOrigin[3];
    // The view slot of the scene plus 1, 0 for a scene that is not a view (nirender
    // src/view_slots.rs). Only the low byte is used. A packet with a structSize of 48 has no
    // view.
    uint32_t view;
    // MGE_LINK_SCENE_REPEAT_MASK and MGE_LINK_SCENE_WALK_DUE; the other bits are 0.
    uint32_t repeatWalk;
} MgeLinkSceneV1;

// The scene packet that the client sends (nirender stream format 10): the fields of
// MgeLinkSceneV1 at the same places, with the camera's position for every camera, and the
// camera's frustum after them.
typedef struct MgeLinkSceneV2 {
    uint32_t structSize;
    // MGE_LINK_SCENE_*
    uint32_t kind;
    // The NiCamera of BeginPaint.
    uint32_t camera;
    // The scene graph root of the camera.
    uint32_t sceneRoot;
    // The NiRenderedTexture that is the target, or 0 for the back buffer.
    uint32_t renderTarget;
    // MGE_LINK_SCENE_HAS_*
    uint32_t flags;
    // The position of the camera in the world space of the game, for every camera. With
    // MGE_LINK_SCENE_HAS_CAMERA_ORIGIN it is exact, and a world matrix that is relative to the
    // camera has its translation relative to this point; without it, it is the camera's own
    // world translation.
    double cameraOrigin[3];
    // As in MgeLinkSceneV1.
    uint32_t view;
    uint32_t repeatWalk;
    // The camera's view frustum: left, right, top, bottom, near, far, after the host's
    // MGE_StreamSceneBegin (its field of view). The client fills it after that call: the host
    // reads it as 0 there.
    float frustum[6];
    // MGE XE fills these two in MGE_StreamSceneBegin; the client sets them to 0 before it.
    // With MGE_LINK_SCENE_MGE_FOG_COLOR in `mgeFlags`, `mgeFogColor` is the fog colour that MGE
    // XE gives the scene's draws: it writes it into the game's fog property
    // (`TES3::DataHandler::sgFogProperty`) at the scene's view transform, in the property's
    // format. Without the bit, MGE XE does not change the fog colour of the scene.
    uint32_t mgeFogColor;
    uint32_t mgeFlags;
} MgeLinkSceneV2;

typedef struct MgeLinkDrawV1 {
    uint32_t structSize;
    // MGE_LINK_DRAW_*
    uint32_t kind;
    // MGE_LINK_CLASS_*
    uint32_t objectClass;
    // MGE_LINK_DRAW_FROM_SORTED_QUEUE, MGE_LINK_DRAW_SKINNED
    uint32_t flags;
    // The NiGeometry, or 0 when the draw has none (a screen polygon).
    uint32_t geometry;
    // The NiGeometryData.
    uint32_t geometryData;
    // The NiSkinInstance, or 0.
    uint32_t skinInstance;
} MgeLinkDrawV1;

// A texture to make. The pixel data belongs to the client and is valid only during the call.
typedef struct MgeLinkTextureV1 {
    uint32_t structSize;
    // MGE_LINK_TEXTURE_*
    uint32_t flags;
    // The size of the first level, and the number of levels.
    uint32_t width;
    uint32_t height;
    uint32_t levels;
    // The D3DFORMAT that the game chose for the texture.
    uint32_t d3dFormat;
    // The format number of the NiPixelFormat of the data, and its first channel mask. A host
    // that reads a file format of its own puts its mark in the mask.
    uint32_t pixelFormat;
    uint32_t pixelFormatTag;
    // 0 for compressed data.
    uint32_t bytesPerPixel;
    // The pixels of all levels in one block.
    const uint8_t* pixels;
    // For each level, the offset of its pixels in the block. There is one more value after
    // the last level: the size of the block.
    const uint32_t* levelOffsets;
    // The width and the height of each level.
    const uint32_t* levelWidths;
    const uint32_t* levelHeights;
} MgeLinkTextureV1;

#ifdef __cplusplus
static_assert(sizeof(void*) == 4, "the render link is for 32-bit code");
static_assert(sizeof(MgeLinkSceneV1) == 56, "MgeLinkSceneV1 size");
static_assert(sizeof(MgeLinkSceneV2) == 88, "MgeLinkSceneV2 size");
static_assert(sizeof(MgeLinkDrawV1) == 28, "MgeLinkDrawV1 size");
static_assert(sizeof(MgeLinkTextureV1) == 52, "MgeLinkTextureV1 size");

extern "C" {
#endif

// The calls of the wgpu path into MGE XE's d3d8.dll (a game without a Direct3D device).
// The plugin finds them by name and calls them on the main thread, with the packets of this
// contract: MGE XE takes its facts of the frame from them, not from the D3D8 calls and not
// from patches of its own in the engine's code.
// A camera's Click starts, before its view transform goes to the device. MGE XE reads the
// camera object that `scene->camera` names (the same process); the eye is `cameraOrigin`.
// MGE XE writes `mgeFogColor` and `mgeFlags`.
void __cdecl MGE_StreamSceneBegin(MgeLinkSceneV2* scene);

// The plugin's lines in MGE XE's log (mgeXE.log): d3d8.dll writes each line of `text` (a text
// can have more than one, at its '\n') as "akulakhan.dll: <line>", with no limit of length. Any
// thread may call it. The plugin finds it by name at its first line; without it the plugin
// writes its own nirender.log.
void __cdecl MGE_LogLine(const char* text);

#ifdef __cplusplus
}
#endif
