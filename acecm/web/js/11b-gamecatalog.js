/* ACECM UI - gamecatalog: what Settings > Game shows. One of the ordered
   classic scripts listed in index.html (see 01-core.js).

   n: name, d: what it does, k: control (pct 0..1 as a percentage, num, sw,
   sel), p: where the value is in the file, o: the enum values in order.
   ⚠ Only what the game's schema or the value itself says. No hard limits:
   the files do not state them, so a slider is a guide and its box takes any
   number. What is not here is in the last section, with the names below. */
const GS_FILE = {
  video: 'video.videosettings', audio: 'audio.audiosettings', input: 'input_settings.inputsettings',
  pads: 'input_devices.inputdeviceconfiguration', keys: 'input_keyboard.keyboardinputconfiguration',
  camera: 'camerasettings.camerasettings', views: 'CarCameras.carcamerausersettings', mirrors: 'CarMirrors.carmirrorsusersettings',
  dash: 'dash_settings.dashsettingsmap', roam: 'GameModes/free_roam.freeroamoptions',
};
/* The last part of an enum value, in words. */
const GS_WORDS = {
  Off: 'Off', On: 'On', OnBoost: 'On, with boost', VeryLow: 'Very low', Low: 'Low', Medium: 'Medium', High: 'High', Ultra: 'Ultra',
  Extreme: 'Extreme', Custom: 'Custom', Adaptive: 'Adaptive', None: 'None', Windowed: 'Window', Borderless: 'Borderless window', Fullscreen: 'Full screen',
  Quality: 'Quality', Balanced: 'Balanced', Performance: 'Performance', UltraQuality: 'Ultra quality', NativeAA: 'Native resolution', DLAA: 'Native resolution (DLAA)',
  HalfRes: 'Half resolution', FullRes: 'Full resolution', Pretty: 'Best looking', Default: 'Standard', Enhanced: 'Enhanced',
  Soft: 'Soft', Natural: 'Natural', Cinematic: 'Cinematic', Single: 'One mirror', Multi: 'Several mirrors', MaxOne: 'One at most', MaxTwo: 'Two at most', All: 'All',
  Light: 'Light', Dark: 'Dark', Aggressive: 'Aggressive', SSAO: 'SSAO', GTAO: 'GTAO', Direct: 'Direct', Assisted: 'Assisted', Smart: 'Smart', Standard: 'Standard', Realistic: 'Realistic', Easy: 'Easy', Fixed: 'Flat', VR: 'With depth', MaxQuality: 'Best quality',
  GREEN: 'Green (little grip)', FAST: 'Fast', OPTIMUM: 'Optimum', CLEAR: 'Clear sky', SCATTERED_CLOUDS: 'Scattered clouds', BROKEN_CLOUDS: 'Broken clouds', OVERCAST: 'Overcast', DRIZZLE: 'Drizzle', RAIN: 'Rain',
  HEAVY_RAIN: 'Heavy rain', DAMP: 'Damp', CUSTOM: 'Custom', STATIC: 'Does not change', DYNAMIC: 'Changes', AllVisible: 'Everything', HideDriver: 'No driver', LockSteeringWheel: 'The wheel does not turn', HideSteeringWheel: 'No steering wheel',
  Visible: 'Shown', Hidden: 'Hidden', Left: 'Left', Right: 'Right', Center: 'Centre',
};
const GS_LEVELS = 'Low Medium High Ultra';
const GS_CATALOG = [
  { id: 'picture', label: 'Picture', groups: [
    { head: 'Screen', items: [
      { f: 'video', p: 'display.window_mode', k: 'sel', e: 'WindowMode', o: 'Windowed Borderless Fullscreen', n: 'Window mode', d: 'Whether the game fills the screen or runs in a window.' },
      { f: 'video', p: 'display.output_width', p2: 'display.output_height', k: 'size', n: 'Resolution', d: 'The game works out several sizes from it, so it is changed in the game.' },
      { f: 'video', p: 'display.v_sync', k: 'sel', e: '', o: 'Off On Adaptive', n: 'Vertical sync', d: 'Waits for the screen before showing each frame: no torn image, a little more delay.' },
      { f: 'video', p: 'display.frame_rate_limit.gameplay_frame_rate_limit', k: 'num', u: 'fps', n: 'Frame limit when driving', d: 'The most frames per second the game draws on track.' },
      { f: 'video', p: 'display.frame_rate_limit.occluded_frame_rate_limit', k: 'num', u: 'fps', n: 'Frame limit in the background', d: 'The most frames per second while another window covers the game.' },
      { f: 'video', p: 'display.frame_rate_limit.menu_frame_rate_limit', k: 'sw', n: 'Limit frames in the menus', d: 'Keeps the graphics card quieter while you are in the menus.' },
      { f: 'video', p: 'display.supersampling', k: 'sel', e: 'Supersampling', o: 'Off 125 150 175 200', n: 'Supersampling', d: 'Draws the image larger than the screen and shrinks it: sharper and heavier.' },
    ] },
    { head: 'Performance', items: [
      { f: 'video', p: 'graphics.upscaling.mode', k: 'sel', e: 'Upscaling', o: 'None DLSS FSR', n: 'Upscaling', d: 'Draws a smaller image and enlarges it to gain frames.', q: 'fps', has: { DLSS: 'graphics.is_dlss_available', FSR: 'graphics.is_fsr_available' } },
      { f: 'video', p: 'graphics.upscaling.dlss_preset', k: 'sel', e: 'DLSS', o: 'DLAA UltraQuality Quality Balanced Performance', n: 'DLSS quality', d: 'Quality looks better; Performance gives more frames. Used when upscaling is DLSS.' },
      { f: 'video', p: 'graphics.upscaling.fsr_preset', k: 'sel', e: 'FSR', o: 'NativeAA UltraQuality Quality Balanced Performance', n: 'FSR quality', d: 'Quality looks better; Performance gives more frames. Used when upscaling is FSR.' },
      { f: 'video', p: 'graphics.frame_generation.mode', k: 'sel', e: 'FrameGeneration', o: 'Off DLSS FSR', n: 'Frame generation', d: 'Adds frames in between the ones the game draws: smoother, with some more delay.', has: { DLSS: 'graphics.can_use_dlss_frame_generation', FSR: 'graphics.can_use_fsr_frame_generation' } },
      { f: 'video', p: 'graphics.frame_generation.multiplier', k: 'sel', e: 'FrameGeneration', o: '2x 3x 4x', n: 'Frames generated', d: 'How many frames you see for each one the game draws.' },
      { f: 'video', p: 'graphics.reflex', k: 'sel', e: 'Reflex', o: 'Off On OnBoost', n: 'NVIDIA Reflex', d: 'Shortens the delay between your hands and the screen on NVIDIA cards.', q: 'latency', has: { On: 'graphics.is_reflex_available', OnBoost: 'graphics.is_reflex_available' } },
    ] },
    { head: 'Detail', items: [
      { f: 'video', p: 'graphics.textureQuality', k: 'sel', e: 'TextureQuality', o: 'VeryLow Low Medium High Ultra', n: 'Textures', d: 'How sharp surfaces look. Uses graphics memory.', q: 'vram' },
      { f: 'video', p: 'graphics.texturePoolSize', k: 'sel', e: 'TexturePoolSize', o: GS_LEVELS, n: 'Texture memory', d: 'How much graphics memory is kept for textures.', q: 'vram' },
      { f: 'video', p: 'graphics.anisotropicFiltering.anisotropicFilteringQuality', k: 'sel', e: 'AnisotropicFilteringQuality', o: 'VeryLow Low Medium High Ultra', n: 'Anisotropic filtering', d: 'Keeps the road sharp in the distance.' },
      { f: 'video', p: 'graphics.materialQuality', k: 'sel', e: 'MaterialQuality', o: 'Low Medium High', n: 'Materials', d: 'Detail of paint, metal, tarmac and other surfaces.' },
      { f: 'video', p: 'graphics.viewDistance.quality', k: 'sel', e: 'ViewDistanceQuality', o: GS_LEVELS, n: 'View distance', d: 'How far away the scenery is drawn.' },
      { f: 'video', p: 'graphics.levelOfDetail.levelOfDetail', k: 'sel', e: 'LevelOfDetailQuality', o: GS_LEVELS, n: 'Scenery detail', d: 'How soon distant objects switch to simpler models.', q: 'lod' },
      { f: 'video', p: 'graphics.levelOfDetail.stableLodQuality', k: 'sel', e: 'StableLodQuality', o: 'Low Medium High', n: 'Steady scenery', d: 'How carefully the scenery changes model, so that it is not noticed.' },
      { f: 'video', p: 'graphics.vehicleLevelOfDetail', k: 'sel', e: 'VehicleLevelOfDetailQuality', o: GS_LEVELS, n: 'Car detail', d: 'How soon distant cars switch to simpler models.', q: 'lod' },
      { f: 'video', p: 'graphics.car_visibility.max_ahead_car', k: 'num', n: 'Cars drawn ahead', d: 'The most cars drawn in front of you.' },
      { f: 'video', p: 'graphics.car_visibility.max_behind_car', k: 'num', n: 'Cars drawn behind', d: 'The most cars drawn behind you.' },
      { f: 'video', p: 'graphics.car_visibility.skip_filtering_when_driving', k: 'sw', n: 'Draw every car when driving', d: 'Ignores the two limits above while you drive.' },
      { f: 'video', p: 'graphics.car_visibility.filter_when_spectating', k: 'sw', n: 'Limit the cars when watching', d: 'Keeps to those limits when you watch others too.' },
      { f: 'video', p: 'graphics.terrain.groundQuality', k: 'sel', e: 'GroundQuality', o: 'Low Medium High', n: 'Ground', d: 'Detail of the ground around the track.' },
      { f: 'video', p: 'graphics.grass', k: 'sel', e: 'GrassDensity', o: 'Off Low Medium High Ultra Extreme', n: 'Grass', d: 'How much grass is drawn.' },
      { f: 'video', p: 'graphics.vegetationWind', k: 'sel', e: 'VegetationWind', o: 'Off On', n: 'Wind in the vegetation', d: 'Trees and grass move with the wind.' },
    ] },
    { head: 'Light and shadows', items: [
      { f: 'video', p: 'graphics.shadow.shadowQuality', k: 'sel', e: 'ShadowQuality', o: 'VeryLow Low Medium High Ultra', n: 'Shadows', d: 'Quality of the shadows of the scenery.' },
      { f: 'video', p: 'graphics.shadow.vehicleShadowQuality', k: 'sel', e: 'VehicleShadowQuality', o: 'Off Low Medium High', n: 'Car shadows', d: 'Quality of the shadows of the cars.' },
      { f: 'video', p: 'graphics.shadow.screenSpaceShadowQuality', k: 'sel', e: 'ScreenSpaceShadowQuality', o: '0ff HalfRes FullRes', n: 'Fine shadows', d: 'Small contact shadows worked out from what is on screen.' },
      { f: 'video', p: 'graphics.ambientOcclusion', k: 'sel', e: 'AmbientOcclusionQuality', o: 'Off Low Medium High Ultra', n: 'Ambient occlusion', d: 'Darkens corners and gaps, where less light gets in.' },
      { f: 'video', p: 'graphics.ambientOcclusionType', k: 'sel', e: 'AmbientOcclusionType', o: 'SSAO GTAO', n: 'Type of ambient occlusion', d: 'GTAO is the more precise and the heavier of the two.' },
      { f: 'video', p: 'graphics.giUpdateFrequency', k: 'sel', e: 'GlobalIlluminationUpdateFrequency', o: 'Medium High Ultra', n: 'Indirect light', d: 'How often the light that bounces off surfaces is worked out.' },
      { f: 'video', p: 'graphics.carReflection.carReflectionQuality', k: 'sel', e: 'CarReflectionQuality', o: GS_LEVELS, n: 'Car reflections', d: 'Quality of what is reflected on the cars.' },
      { f: 'video', p: 'graphics.enviromentReflection', k: 'sel', e: 'EnvironmentReflectionQuality', o: 'Low Medium High', n: 'Scenery reflections', d: 'Quality of the reflections on the scenery.' },
      { f: 'video', p: 'graphics.clouds.cloudsQuality', k: 'sel', e: 'CloudsQuality', o: GS_LEVELS, n: 'Clouds', d: 'Detail of the clouds.' },
      { f: 'video', p: 'graphics.clouds.cloudsRenderingMode', k: 'sel', e: 'CloudsRenderingMode', o: 'Performance Pretty', n: 'How clouds are drawn', d: 'For speed or for looks.' },
      { f: 'video', p: 'graphics.volumetricsQuality', k: 'sel', e: 'VolumetricsQuality', o: 'Off Low Medium High Ultra', n: 'Fog and light beams', d: 'Quality of the light seen through air, fog and mist.' },
      { f: 'video', p: 'graphics.particles.quality', k: 'sel', e: 'ParticlesQuality', o: GS_LEVELS, n: 'Smoke and dust', d: 'Quality of smoke, dust, sparks and spray.' },
      { f: 'video', p: 'graphics.rain.quality', k: 'sel', e: 'RainQuality', o: 'Default Enhanced', n: 'Rain', d: 'Quality of the rain.' },
    ] },
    { head: 'Look of the image', items: [
      { f: 'video', p: 'graphics.msaa', k: 'sel', e: 'MSAA', o: 'Off 2x 4x 8x', n: 'MSAA', d: 'Smooths jagged edges. Heavier the higher it is.', q: 'antialiasing' },
      { f: 'video', p: 'graphics.antialising.fxaa.enable', k: 'sw', n: 'FXAA', d: 'Smooths jagged edges at almost no cost; the image gets a little softer.', q: 'antialiasing' },
      { f: 'video', p: 'graphics.sharpening.strength', k: 'pct', n: 'Sharpening', d: 'Makes the edges of the image crisper.' },
      { f: 'video', p: 'graphics.textureSharpness', k: 'num', n: 'Texture sharpness', d: 'Makes surfaces crisper. 0 is the normal value.' },
      { f: 'video', p: 'graphics.motionBlur.quality', k: 'sel', e: 'MotionBlurQuality', o: 'Off Low Medium High Ultra', n: 'Motion blur', d: 'Blurs what moves fast.' },
      { f: 'video', p: 'graphics.motionBlur.strength', k: 'pct', n: 'Motion blur strength', d: 'How strong the blur is.' },
      { f: 'video', p: 'graphics.motionBlur.centralClarity', k: 'pct', n: 'Clear centre', d: 'Keeps the middle of the image free of motion blur.' },
      { f: 'video', p: 'graphics.depthOfField', k: 'sel', e: 'DepthOfFieldQuality', o: 'Off Low Medium High Ultra', n: 'Depth of field', d: 'Blurs what is out of focus, as a photo camera does.' },
      { f: 'video', p: 'graphics.veil', k: 'sel', e: 'Veil', o: 'Off Soft Natural Cinematic', n: 'Glow around lights', d: 'Style of the haze around bright areas.' },
      { f: 'video', p: 'graphics.exposureBias', k: 'num', n: 'Exposure', d: 'Brightens or darkens the image. 0 is the normal value.' },
      { f: 'video', p: 'graphics.exposureFusion', k: 'num', n: 'Balance of light and shade', d: 'Evens out the very bright and the very dark parts. 0 is off.' },
      { f: 'video', p: 'graphics.photoLook', k: 'num', n: 'Photo look', d: 'Strength of the photographic finish. 0 is off.' },
      { f: 'video', p: 'graphics.post_processing_preset', k: 'text', n: 'Image style', d: 'The finish of the image. It is chosen in the game.' },
    ] },
    { head: 'Triple screens', items: [
      { f: 'video', p: 'display.triple_screen.width', k: 'num', n: 'Screen width', d: 'Width of each screen, in the unit the game asks for.' },
      { f: 'video', p: 'display.triple_screen.distance', k: 'num', n: 'Distance to the screen', d: 'From your eyes to the middle screen, in that same unit.' },
      { f: 'video', p: 'display.triple_screen.screen_angle', k: 'num', u: '°', n: 'Angle of the side screens', d: 'How far the side screens are turned towards you.' },
      { f: 'video', p: 'display.triple_screen.bezel', k: 'num', n: 'Bezel', d: 'Width of the frame between screens, so the image lines up.' },
    ] },
    { head: 'Wide view correction', items: [
      { f: 'video', p: 'display.panini.distance', k: 'num', n: 'Correction', d: 'Straightens what a wide field of view stretches at the sides. 0 is off.' },
      { f: 'video', p: 'display.panini.vertical_compression', k: 'num', n: 'Vertical correction', d: 'The same, up and down.' },
    ] },
    { head: 'AI image (DLSS)', need: 'graphics.is_dlss_neural_rendering_available', note: 'This PC cannot use it, or the game has not enabled it.', items: [
      { f: 'video', p: 'graphics.neural_rendering.mode', k: 'sel', e: 'NeuralRendering', o: 'Off On', n: 'AI image', d: 'The graphics card redraws the image with AI.' },
      { f: 'video', p: 'graphics.neural_rendering.performance_mode', k: 'sel', e: 'NeuralRenderingPerformance', o: 'UltraQuality MaxQuality', n: 'AI image quality', d: 'How much work goes into it.' },
      { f: 'video', p: 'graphics.neural_rendering.intensity', k: 'pct', n: 'AI image strength', d: 'How much the image changes.' },
      { f: 'video', p: 'graphics.neural_rendering.tone_strength', k: 'pct', n: 'Effect on light and colour', d: 'How much it changes the tones.' },
      { f: 'video', p: 'graphics.neural_rendering.structure_strength', k: 'pct', n: 'Effect on shapes', d: 'How much it changes the detail.' },
      { f: 'video', p: 'graphics.neural_rendering.skin_structure_strength', k: 'pct', n: 'Effect on people', d: 'The same, on skin.' },
      { f: 'video', p: 'graphics.neural_rendering.style', k: 'num', n: 'AI image style', d: 'Number of the style the game uses.' },
      { f: 'video', p: 'graphics.neural_rendering.auto_mask', k: 'sw', n: 'Choose the areas by itself', d: 'Lets it decide which parts of the image to change.' },
    ] },
  ] },
  { id: 'sound', label: 'Sound', groups: [
    { head: 'Volume', items: [
      { f: 'audio', p: 'volumes.main', k: 'pct', n: 'Master volume', d: 'Raises or lowers everything.' },
      { f: 'audio', p: 'volumes.engine_int', k: 'pct', n: 'Engine, from inside', d: 'Your engine in the cockpit views.' },
      { f: 'audio', p: 'volumes.engine_ext', k: 'pct', n: 'Engine, from outside', d: 'Your engine in the outside views.' },
      { f: 'audio', p: 'volumes.tyres', k: 'pct', n: 'Tyres', d: 'Squeal and rolling noise of the tyres.' },
      { f: 'audio', p: 'volumes.wind', k: 'pct', n: 'Wind', d: 'Noise of the air at speed.' },
      { f: 'audio', p: 'volumes.parts', k: 'pct', n: 'Car parts', d: 'Noise of the mechanical parts of the car.' },
      { f: 'audio', p: 'volumes.bodywork', k: 'pct', n: 'Bodywork', d: 'Noise of the body of the car.' },
      { f: 'audio', p: 'volumes.damages', k: 'pct', n: 'Damage', d: 'Sounds of a damaged car.' },
      { f: 'audio', p: 'volumes.opponent', k: 'pct', n: 'Other cars', d: 'The cars you race against.' },
      { f: 'audio', p: 'volumes.traffic', k: 'pct', n: 'Traffic', d: 'The traffic of free roam.' },
      { f: 'audio', p: 'volumes.environment', k: 'pct', n: 'Surroundings', d: 'Sounds of the place around the track.' },
      { f: 'audio', p: 'volumes.gui', k: 'pct', n: 'Menus', d: 'Clicks and warnings of the interface.' },
      { f: 'audio', p: 'volumes.music', k: 'pct', n: 'Music', d: 'The music of the game.' },
    ] },
    { head: 'Horns and device', items: [
      { f: 'audio', p: 'volumes.opponent_horn', k: 'sw', n: 'Horns of other cars', d: 'Hear the horn of other cars.' },
      { f: 'audio', p: 'volumes.opponent_horn_racing', k: 'sw', n: 'Horns of other cars in a race', d: 'Hear them during races too.' },
      { f: 'audio', p: 'device.DeviceName', k: 'text', n: 'Sound device', d: 'Where the game plays its sound. It is chosen in the game.' },
    ] },
  ] },
  { id: 'wheel', label: 'Wheel and controller', groups: [
    { head: 'Force feedback', items: [
      { f: 'input', p: 'device_settings.ffb_gain', k: 'pct', n: 'Force feedback strength', d: 'How hard the wheel pushes back.', q: 'ffb gain' },
      { f: 'input', p: 'device_settings.min_damper', k: 'pct', n: 'Minimum damping', d: 'The resistance the wheel always has.', q: 'ffb' },
      { f: 'input', p: 'device_settings.damper_gain', k: 'pct', n: 'Damping', d: 'Resistance to turning the wheel quickly.', q: 'ffb' },
      { f: 'input', p: 'device_settings.dynamic_damping', k: 'pct', n: 'Dynamic damping', d: 'Resistance that changes with what the car is doing.', q: 'ffb' },
      { f: 'input', p: 'device_settings.true_force_gain', k: 'pct', n: 'TrueForce', d: 'Strength of the TrueForce effects, on wheels that have them.', q: 'ffb logitech' },
      { f: 'input', p: 'device_settings.use_manufacturers_extras', k: 'sw', n: 'Extras of your wheel', d: 'Uses the functions of your wheel\'s maker, such as lights or displays.', q: 'fanatec logitech moza simagic' },
    ] },
    { head: 'Added effects', items: [
      { f: 'input', p: 'ffb_enhancements.rumble_gain', k: 'pct', n: 'Rumble', d: 'Extra vibration in the wheel.', q: 'ffb vibration' },
      { f: 'input', p: 'ffb_enhancements.curbs_gain', k: 'pct', n: 'Kerbs', d: 'Extra vibration when you ride a kerb.', q: 'ffb curbs' },
      { f: 'input', p: 'ffb_enhancements.gforce_gain', k: 'pct', n: 'G-forces', d: 'Extra weight in the wheel from the forces on the car.', q: 'ffb' },
      { f: 'input', p: 'ffb_enhancements.slips_gain', k: 'pct', n: 'Sliding', d: 'Extra vibration when the tyres slide.', q: 'ffb slide' },
      { f: 'input', p: 'ffb_enhancements.abs_gain', k: 'pct', n: 'ABS', d: 'Extra vibration when the ABS works.', q: 'ffb' },
    ] },
    { head: 'Steering', items: [
      { f: 'input', p: 'device_settings.steer_lock', k: 'num', u: '°', n: 'Steering rotation', d: 'How many degrees your wheel turns from end to end.', q: 'steering lock degrees rotation' },
      { f: 'input', p: 'device_settings.soft_lock', k: 'sw', n: 'Stop at the car\'s limit', d: 'The wheel goes hard where the steering of the car ends.', q: 'soft lock' },
      { f: 'input', p: 'device_settings.steer_filter', k: 'pct', n: 'Steering filter', d: 'Smooths your steering; higher responds later.' },
      { f: 'input', p: 'device_settings.speed_sensitivity', k: 'pct', n: 'Speed sensitivity', d: 'How much the steering changes with speed.' },
      { f: 'input', p: 'device_settings.gear_shift_debouncing_ms', k: 'num', n: 'Gear change pause', d: 'Ignores a second press of the paddle that comes too soon.' },
    ] },
    { head: 'Controller', items: [
      { f: 'input', p: 'device_settings.joypad_steer_assist_mode', k: 'sel', e: '', o: 'Direct Assisted Smart', n: 'Steering help', d: 'Direct follows the stick; the other two correct the steering for you.', q: 'joypad gamepad' },
      { f: 'input', p: 'device_settings.steer_assist_weight', k: 'pct', n: 'Strength of the steering help', d: 'How much it steps in.', q: 'joypad gamepad' },
      { f: 'input', p: 'device_settings.vibrations', k: 'pct', n: 'Vibration', d: 'How strongly the controller vibrates.', q: 'joypad gamepad rumble' },
    ] },
  ] },
  { id: 'binds', label: 'Keys and buttons', binds: true, groups: [] },
  { id: 'cameras', label: 'Cameras', groups: [
    { head: 'Movement', items: [
      { f: 'camera', p: 'general_movement', k: 'pct', n: 'Camera movement', d: 'How much the camera moves with the car.' },
      { f: 'camera', p: 'onboard_movement', k: 'pct', n: 'Movement on board', d: 'The same, for the cameras inside the car.' },
      { f: 'camera', p: 'bonnet_factor', k: 'pct', n: 'Movement on the bonnet', d: 'The same, for the bonnet camera.' },
      { f: 'camera', p: 'dashcam_factor', k: 'pct', n: 'Movement on the dashboard', d: 'The same, for the dashboard camera.' },
      { f: 'camera', p: 'horizon_lock', k: 'pct', n: 'Keep the horizon level', d: 'How much the view stays with the horizon instead of the car.' },
      { f: 'camera', p: 'enableShake', k: 'sw', n: 'Camera shake', d: 'Shakes the view with bumps and forces.' },
      { f: 'camera', p: 'shakeRandomBlend', k: 'pct', n: 'Random shake', d: 'How much of the shake is random.' },
      { f: 'camera', p: 'gForceLag', k: 'num', n: 'Delay with the forces', d: 'How late the camera answers to braking and corners.' },
      { f: 'camera', p: 'worldAligned', k: 'sw', n: 'Follow the world, not the car', d: 'Keeps the camera level while the car leans.' },
      { f: 'camera', p: 'chasecam_rotation_lag_speed', k: 'num', n: 'Chase camera response', d: 'How fast the outside camera follows the turns of the car.' },
    ] },
    { head: 'Looking around', items: [
      { f: 'camera', p: 'look_around_speed', k: 'num', n: 'Look around speed', d: 'How fast the view turns when you look to the sides.' },
      { f: 'camera', p: 'look_with_steer_gain', k: 'pct', n: 'Look into the corner', d: 'Turns the view with the steering wheel.' },
      { f: 'camera', p: 'look_with_steer_smoothing', k: 'pct', n: 'Smoothness when looking into the corner', d: 'Makes that turn of the view gentler.' },
      { f: 'camera', p: 'look_with_steer_gamma', k: 'num', n: 'Curve of that turn', d: 'How it grows as you turn the wheel.' },
      { f: 'input', p: 'track_ir.sensitivity', k: 'pct', n: 'TrackIR sensitivity', d: 'How much the view moves with your head, if you use TrackIR.' },
    ] },
    { head: 'Field of view', list: { f: 'views', p: 'drivableSettings.fovs', k: 'num', u: '°', n: 'Driving view {0}', d: 'Wider shows more and makes everything look further away.', q: 'fov' }, note: 'In the order the game keeps its driving views.' },
  ] },
  { id: 'mirrors', label: 'Mirrors and displays', groups: [
    { head: 'Mirrors of the car', items: [
      { f: 'video', p: 'graphics.mirror.mirror_mode', k: 'sel', e: 'Mirror', o: 'Off Single Multi', n: 'Mirrors', d: 'How many mirrors show a live image. Several cost more.' },
      { f: 'video', p: 'graphics.mirror.mirror_resolution', k: 'sel', e: 'MirrorResolution', o: GS_LEVELS, n: 'Mirror resolution', d: 'How sharp the image in the mirrors is.' },
      { f: 'video', p: 'graphics.mirror.mirror_view_distance', k: 'sel', e: 'MirrorViewDistance', o: GS_LEVELS, n: 'Mirror view distance', d: 'How far away you can see in the mirrors.' },
      { f: 'video', p: 'graphics.mirror.mirror_level_of_detail', k: 'sel', e: 'MirrorLevelOfDetailQuality', o: GS_LEVELS, n: 'Mirror detail', d: 'Detail of the cars and scenery in the mirrors.' },
      { f: 'video', p: 'graphics.mirror.alternate_rendering', k: 'sw', n: 'Take turns', d: 'Draws one mirror per frame: lighter, less smooth.' },
      { f: 'video', p: 'graphics.mirror.disable_smoothing', k: 'sw', n: 'No smoothing in the mirrors', d: 'Leaves the edges in the mirrors as they are: lighter.' },
      { f: 'video', p: 'graphics.mirror.multi_mode_vr', k: 'sel', e: 'Multi', o: 'Fixed VR', n: 'Several mirrors in VR', d: 'Drawn flat, or with depth.' },
    ] },
    { head: 'Virtual mirror', items: [
      { f: 'mirrors', p: 'virtualMirror.enabled', k: 'sw', n: 'Virtual mirror', d: 'A mirror on the screen, over the view.' },
      { f: 'mirrors', p: 'virtualMirror.scale', k: 'num', n: 'Size', d: 'Size of the virtual mirror.' },
      { f: 'mirrors', p: 'virtualMirror.offset_horizontal', k: 'num', n: 'Horizontal position', d: 'Moves it sideways.' },
      { f: 'mirrors', p: 'virtualMirror.offset_vertical', k: 'num', n: 'Vertical position', d: 'Moves it up or down.' },
    ] },
    { head: 'Displays of the car', items: [
      { f: 'video', p: 'graphics.num_dash_displays', k: 'sel', e: 'NumDashDisplays', o: 'MaxOne MaxTwo All', n: 'Live displays', d: 'How many screens of the car are drawn live.' },
    ] },
  ] },
  { id: 'cars', label: 'Car by car', cars: true, groups: [] },
  { id: 'roam', label: 'Free roam', groups: [
    { head: 'Time', items: [
      { f: 'roam', p: 'time_of_day.hour', k: 'num', n: 'Hour', d: 'The hour it is when you start, from 0 to 23.' },
      { f: 'roam', p: 'time_of_day.minute', k: 'num', n: 'Minute', d: 'And the minute.' },
      { f: 'roam', p: 'time_of_day.time_multiplier', k: 'num', u: '×', n: 'Speed of time', d: '1 is real time.' },
      { f: 'roam', p: 'weather_preset.type', k: 'word', e: 'GameModeSelectionWeatherType', n: 'Weather', d: 'It is chosen in Drive > Free roam, with all that goes with it.' },
      { f: 'roam', p: 'weather_preset.initial_grip', k: 'sel', e: 'InitialGrip', o: 'GREEN FAST OPTIMUM', n: 'Grip', d: 'How much rubber there is on the road when you start.' },
    ] },
    { head: 'Traffic', items: [
      { f: 'roam', p: 'traffic_quantity', k: 'sel', e: 'FreeRoamTrafficQuantity', o: 'Off Low Medium High', n: 'Amount of traffic', d: 'How many cars there are on the road.' },
      { f: 'roam', p: 'traffic_mode', k: 'sel', e: 'FreeRoamTrafficMode', o: 'Standard Realistic', n: 'Kind of traffic', d: 'How the other drivers behave.' },
      { f: 'roam', p: 'enable_traffic_collisions', k: 'sw', n: 'Collisions with traffic', d: 'Off, you go through the other cars.' },
    ] },
    { head: 'Driving', items: [
      { f: 'roam', p: 'experience', k: 'sel', e: 'FreeRoamExperience', o: 'Easy Realistic', n: 'Experience', d: 'How demanding free roam is.' },
      { f: 'roam', p: 'show_navigation_line', k: 'sw', n: 'Route on the road', d: 'Draws the way to go on the road.' },
      { f: 'roam', p: 'show_navigation_turns', k: 'sw', n: 'Turn signs', d: 'Tells you of the next turn.' },
    ] },
  ] },
  { id: 'aids', label: 'Driving aids', aids: true, groups: [] },
  { id: 'vr', label: 'Virtual reality', groups: [
    { head: '', items: [
      { f: 'video', p: 'vr.pixel_density', k: 'num', u: '%', n: 'Pixel density', d: 'Resolution of the image in the headset. Higher is sharper and heavier.' },
      { f: 'video', p: 'vr.world_scale', k: 'num', n: 'World scale', d: 'How big the world looks. 1 is its real size.' },
      { f: 'video', p: 'vr.foveated_rendering', k: 'sel', e: 'FoveatedRendering', o: 'Off Low Medium Aggressive', n: 'Foveated rendering', d: 'Draws the edges of the view with less detail to gain frames.' },
      { f: 'video', p: 'vr.prefer_framerate_over_latency', k: 'sw', n: 'Frames before delay', d: 'Favours steady frames over the shortest delay.' },
      { f: 'video', p: 'vr.enable_spectator_view', k: 'sw', n: 'View on the monitor', d: 'Shows a view for others on the monitor.' },
      { f: 'video', p: 'vr.sunglasses', k: 'sel', e: 'Sunglass', o: 'Off Light Dark', n: 'Sunglasses', d: 'Darkens the image in the headset.' },
      { f: 'video', p: 'vr.quad_views', k: 'sw', n: 'Quad views', d: 'Draws the centre of the view sharp and the rest lighter, on headsets that allow it.' },
      { f: 'video', p: 'vr.quad_views_preset', k: 'sel', e: 'QuadViewsPreset', o: 'Performance Balanced Quality Custom', n: 'Quad views quality', d: 'How sharp the centre and the rest are.' },
      { f: 'video', p: 'vr.focus_pixel_density', k: 'num', n: 'Density at the centre', d: 'Sharpness of the centre with quad views.' },
      { f: 'video', p: 'vr.focus_sharpen', k: 'num', n: 'Sharpening at the centre', d: 'Extra crispness at the centre with quad views.' },
      { f: 'video', p: 'vr.eye_tracked_foveated_rendering', k: 'sw', n: 'Follow your eyes', d: 'The sharp area goes where you look, on headsets that can tell.' },
      { f: 'video', p: 'vr.single_pass_stereo', k: 'sw', n: 'Both eyes at once', d: 'Draws the two eyes in one go: lighter.' },
      { f: 'video', p: 'vr.disable_hidden_area_mask', k: 'sw', n: 'Draw the hidden edges', d: 'Also draws what the lenses do not let you see. Only for headsets that show black corners.' },
    ] },
  ] },
  { id: 'copies', label: 'Backups and sharing', groups: [] },
  { id: 'raw', label: 'Everything else', groups: [] },
];
/* "Car by car": p is inside the car's own part of the file. */
const GS_CAR_SEAT = [
  { p: 'visibility', k: 'sel', e: 'SeatVisibility', o: 'AllVisible HideDriver LockSteeringWheel HideSteeringWheel', n: 'Driver and steering wheel', d: 'What you see of them from the cockpit.' },
  { p: 'halo_visibility', k: 'sel', e: 'HaloVisibility', o: 'Visible Hidden', n: 'Halo', d: 'The bar over the cockpit, on the cars that have it.' },
  { p: 'render_dash_display', k: 'sw', n: 'Dash display on the screen', d: 'Shows the display of the car over the view.' },
  { p: 'dash_display_transparency', k: 'pct', n: 'Transparency of that display', d: 'Higher lets you see more of what is behind.' },
];
const GS_CAR_SIDE = { Left: 'Left mirror', Right: 'Right mirror', Center: 'Centre mirror' };
const GS_CAR_MIRROR = [
  { p: 'is_disabled', k: 'sw', n: 'Turn it off', d: 'On, it shows no image.' },
  { p: 'yaw', k: 'num', n: 'To the sides', d: 'Turns it left or right. 0 is how the car comes.' },
  { p: 'pitch', k: 'num', n: 'Up and down', d: 'Tilts it. 0 is how the car comes.' },
  { p: 'fov', k: 'num', n: 'Angle', d: 'How much it takes in. 0 is how the car comes.' },
  { p: 'vr_yaw', k: 'num', n: 'To the sides, in VR', d: 'The same, with a headset.' },
  { p: 'vr_pitch', k: 'num', n: 'Up and down, in VR', d: 'The same, with a headset.' },
  { p: 'vr_fov', k: 'num', n: 'Angle, in VR', d: 'The same, with a headset.' },
];
const GS_CAR_EYE = [
  { p: 'x', k: 'num', n: 'Position, sideways', d: 'From the middle of the car.' },
  { p: 'y', k: 'num', n: 'Position, height', d: 'Higher raises the view.' },
  { p: 'z', k: 'num', n: 'Position, front to back', d: 'Along the car.' },
];
const GS_CAR_TILT = [
  { p: 'x', k: 'num', u: '°', n: 'Look up or down', d: 'Tilt of the view.' },
  { p: 'y', k: 'num', u: '°', n: 'Look to the sides', d: '180 looks straight ahead.' },
  { p: 'z', k: 'num', u: '°', n: 'Lean', d: 'Leans the view to one side.' },
];
const GS_AIDS = {
  damage_pct: 'How much hits and wear hurt the car. 0 is no damage.', stability_control: 'How much the game holds the car straight for you.',
  automatic_gearbox: 'The car changes gear by itself.', automatic_clutch: 'The clutch works by itself.', automatic_clutch_on_start: 'The clutch works by itself when you set off.',
  manual_ignition: 'The engine starts by itself.', automatic_pit_limiter: 'Keeps to the pit lane speed by itself.', automatic_drs: 'The DRS opens by itself where it is allowed.',
  automatic_blip: 'Blips the throttle for you when changing down.', automatic_lights: 'The lights come on by themselves.', automatic_wipers: 'The wipers work by themselves.',
  ideal_line: 'Draws the best line on the track.', standing_start_assist: 'Helps you set off without spinning the wheels.',
};
/* The parts of the game's files that only show in "Everything else": what each
   level is called, by its own name in the file. The rest of the names are made
   from the file's. */
const GS_NAMES = {
  display: 'Screen', graphics: 'Graphics', vr: 'Virtual reality', device_settings: 'Wheel and controller', panini: 'Wide view correction', drivableSettings: 'Driving views', onboardSettings: 'On board views',
  window_width: 'Window width', window_height: 'Window height', child_width: 'Inner width', child_height: 'Inner height', render_width: 'Width it draws at', render_height: 'Height it draws at',
  aspect_ratio_x: 'Shape of the screen, width', aspect_ratio_y: 'Shape of the screen, height', monitor_name: 'Monitor', monitor: 'Number of the monitor', physics_late_latching: 'Late reading of the physics',
  is_fullscreen: 'Full screen now', is_maximized: 'Maximized now', is_triple: 'Triple screens now', is_stereo: 'In VR now', overallGraphics: 'Overall preset',
  anisotropicFiltering: 'Anisotropic filtering', carReflection: 'Car reflections', levelOfDetail: 'Scenery detail', clouds: 'Clouds', antialising: 'Edge smoothing', shadow: 'Shadows', motionBlur: 'Motion blur', mirror: 'Mirrors',
  car_visibility: 'Cars drawn', particles: 'Smoke and dust', viewDistance: 'View distance', frame_generation: 'Frame generation', upscaling: 'Upscaling', neural_rendering: 'AI image', presets: 'What each quality uses',
  customSettings: 'Values of its own', carReflectionCustomSettings: 'Values of its own', levelOfDetailCustomSettings: 'Values of its own', cloudsCustomSettings: 'Values of its own',
  low: 'Low', medium: 'Medium', high: 'High', ultra: 'Ultra', overallDistance: 'Everything', objectDistance: 'Objects', treeDistance: 'Trees', vegetationDistance: 'Vegetation', crowdDistance: 'Crowd', shadowDistance: 'Shadows', mirrorDistance: 'In the mirrors',
  mainAnisotropicFiltering: 'In the main view', mainLowAnisotropicFiltering: 'In the main view, minor surfaces', cubemapMirrorAnisotropicFiltering: 'In mirrors and reflections', mainAnisotropicMipBias: 'Sharpness from afar', mainLowAnisotropicMipBias: 'Sharpness from afar, minor surfaces',
  vehicleCubemapResolution: 'Resolution on the bodywork', cockpitCubemapResolution: 'Resolution in the cockpit', vehicleCubemapFarPlane: 'Reach on the bodywork', cockpitCubemapFarPlane: 'Reach in the cockpit',
  mainLodDistanceScale: 'Distance in the main view', mirrorLodDistanceScale: 'Distance in the mirrors', cubemapLodDistanceScale: 'Distance in reflections', shadowLodDistanceScale: 'Distance in shadows',
  mainLodOutDistanceScale: 'Where it disappears, main view', mirrorLodOutDistanceScale: 'Where it disappears, mirrors', cubemapLodOutDistanceScale: 'Where it disappears, reflections', shadowLodOutDistanceScale: 'Where it disappears, shadows',
  carFixedLodInCubemapRendering: 'Car model in reflections', carFixedLodInMirrorRendering: 'Car model in the mirrors', carFixedLodInShadowRendering: 'Car model in shadows',
  stableLodDistance: 'Distance of the steady scenery', experimentalStableLod: 'Steady scenery (experimental)', resolution: 'Resolution', renderingTimeslicedOverFramesNumber: 'Frames it is spread over',
  ksmsaa: 'KSMSAA', enable: 'On', experimentalStableShadows: 'Steady shadows (experimental)', stableShadowCascades: 'Steady shadows from afar', multi_mode: 'How several mirrors are drawn', essential: 'Always the essential ones',
  dlss_frame_generation_max_multiplier: 'Most frames DLSS can generate', fsr_custom_val: 'FSR, value of its own', dlss_custom_val: 'DLSS, value of its own', render_to_intermediate_target: 'Draw to a middle step', log_vr_pacing: 'Note the rhythm of VR in the log', quad_views_active: 'Quad views in use',
  is_dlss_available: 'DLSS', is_fsr_available: 'FSR', is_reflex_available: 'NVIDIA Reflex', is_dlss_frame_generation_available: 'DLSS frame generation', is_fsr_frame_generation_available: 'FSR frame generation', is_dlss_neural_rendering_available: 'AI image',
  can_use_dlss_frame_generation: 'DLSS frame generation, now', can_use_dlss_frame_generation_2x: 'DLSS frame generation, 2x', can_use_dlss_frame_generation_3x: 'DLSS frame generation, 3x', can_use_dlss_frame_generation_4x: 'DLSS frame generation, 4x',
  can_use_fsr_frame_generation: 'FSR frame generation, now', can_use_fsr_frame_generation_2x: 'FSR frame generation, 2x', can_use_fsr_frame_generation_3x: 'FSR frame generation, 3x', can_use_fsr_frame_generation_4x: 'FSR frame generation, 4x',
  can_use_eye_tracking: 'Eye tracking', can_use_quad_views: 'Quad views', last_used_drivable_index: 'Last driving view used', last_used_onboard_index: 'Last on board view used', singleModeFov: 'Angle with one mirror',
  time_of_day: 'Date and time', year: 'Year', month: 'Month', day: 'Day', hour: 'Hour', minute: 'Minute', second: 'Second', weather_preset: 'Weather', weather_data: 'The weather now', noise_data: 'How the wind and clouds vary', dynamic_weather_data: 'How the weather changes', behaviour: 'Behaviour',
  mean_ambient_temperature_c: 'Average air temperature, °C', ambient_temperature_c: 'Air temperature, °C', wind_speed: 'Wind', wind_gust: 'Gusts', wind_direction: 'Wind direction', cloud_coverage: 'Clouds', gloominess: 'Darkness of the sky', precipitation: 'Rain', fog: 'Fog', humidity: 'Humidity', initial_global_wetness: 'Water on the road at the start', is_dynamic_weather: 'It changes with time',
  sun_position: 'Where the sun is', moon_position: 'Where the moon is', starting_spawn_group_guid: 'Start place (number of the game)',
  vr_yaw: 'To the sides, in VR', vr_pitch: 'Up and down, in VR', vr_fov: 'Angle, in VR', yaw: 'To the sides', pitch: 'Up and down', fov: 'Angle', fovs: 'Field of view', mirrors: 'Mirrors', positions: 'Position', rotations: 'Tilt', mapCarCameraData: 'By car', mapCarMirrorData: 'By car', mapDashSettings: 'By car',
  onboardFov: 'Field of view on board', rearCamera: 'Rear camera',
};
/* What the game notes for itself: shown, never changed from here. */
const GS_FIXED = /^((major_)?version|is_.*|can_use_.*|deprecated_.*|.*_max_multiplier|monitor(_name)?|(window|child|render)_(width|height)|aspect_ratio_.|last_used_.*|quad_views_active|overallGraphics|starting_spawn_group_guid)$/;
/* The game's actions, in words. One that is not here shows the game's own. */
const GS_ACTIONS = {
  Car_Steer_Left: 'Steer left', Car_Steer_Right: 'Steer right', Car_Steer: 'Steering', Car_Gas: 'Throttle', Car_Brake: 'Brake', Car_Clutch: 'Clutch', Car_Handbrake: 'Handbrake',
  Car_Paddle_Gear: 'Change gear', Car_Shifter_Gear: 'Gear on the shifter', Car_Shifter_Gear_Reverse: 'Reverse', Car_H_Shifter_Toggle: 'H shifter on or off',
  Car_Light_Cycle: 'Lights', Car_Light_Direct: 'Lights', Car_Flashing_Lights: 'Flash the lights', Car_Rain_Lights: 'Rain light', Car_Direction_Light_Left: 'Left indicator', Car_Direction_Light_Right: 'Right indicator',
  Car_Warning_Lights: 'Hazard lights', Car_Retractable_HeadLights_Toggle: 'Pop-up headlights', Car_Ignition_Toggle: 'Ignition', Car_Starter: 'Start the engine', Car_Pit_Limiter_Toggle: 'Pit limiter', Car_Horn: 'Horn',
  Car_TractionControl_Cycle: 'Traction control', Car_TractionControl_Cut_Cycle: 'Traction control cut', Car_ABS_Cycle: 'ABS', Car_ESC_Cycle: 'Stability control', Car_Engine_Map_Cycle: 'Engine map', Car_Brake_Bias_Cycle: 'Brake balance',
  Car_Turbo_Level_Cycle: 'Turbo level', Car_Ers_Recharge_Cycle: 'ERS recharge', Car_Ers_Deployment_Cycle: 'ERS deployment', Car_Ers_Heat_Charging_Toggle: 'ERS heat charging', Car_Ers_Overtake: 'ERS overtake', Car_DRS_Toggle: 'DRS',
  Car_PerformanceMode_Cycle: 'Performance mode', Car_Display_Device_Cycle: 'Change display', Car_Display_Page_Cycle: 'Display page', Car_Wipers_Cycle: 'Wipers', Car_FFB_Gain: 'Force feedback strength', Car_FreeRoamReset: 'Put the car back (free roam)', Car_FreeRoamRefuel: 'Refuel (free roam)',
  Car_Mirrors_Cycle: 'Choose mirror', Car_Mirrors_Pitch: 'Mirror up and down', Car_Mirrors_Yaw: 'Mirror to the sides', Car_Mirrors_Fov: 'Mirror angle',
  Camera_Drivable: 'Driving views', Camera_OnBoardFree: 'Free camera on board', Camera_Free: 'Free camera', Camera_Track: 'Track cameras', Camera_Helicopter: 'Helicopter camera', Camera_Onboard: 'On board cameras', Camera_Walk: 'Walk around',
  Camera_ResetView: 'Reset the view', Camera_LookLeft: 'Look left', Camera_LookRight: 'Look right', Camera_LookBehind: 'Look behind', Camera_LookBack: 'Look behind', Camera_Forward: 'Camera forward', Camera_Backward: 'Camera back', Camera_PanLeft: 'Camera left', Camera_PanRight: 'Camera right', Camera_PanUp: 'Camera up', Camera_PanDown: 'Camera down',
  Camera_Select_Next_Car: 'Next car', Camera_Select_Prev_Car: 'Previous car', Camera_Select_Player_Car: 'Your car',
  UI_Up: 'Menu: up', UI_Down: 'Menu: down', UI_Left: 'Menu: left', UI_Right: 'Menu: right', UI_PageUp: 'Menu: previous page', UI_PageDown: 'Menu: next page', UI_Confirm: 'Menu: accept', UI_Cancel: 'Menu: back', UI_Menu: 'Open the menu',
  UI_ToggleHud: 'Show or hide the on-screen information', UI_CycleNameplateVisibility: 'Name tags of the cars', UI_Toggle_Virtual_Mirror: 'Virtual mirror', UI_OpenMap: 'Map', UI_ShowPoi: 'Points of interest', UI_Cycle_Mfd_Up: 'Information panel: up', UI_Cycle_Mfd_Down: 'Information panel: down',
  UI_Vr_Panel_Forward: 'VR panel: further', UI_Vr_Panel_Backward: 'VR panel: closer', UI_Vr_Panel_ScaleUp: 'VR panel: bigger', UI_Vr_Panel_ScaleDown: 'VR panel: smaller', UI_Vr_Settings_Reset: 'VR panel: reset',
};
/* Windows key codes that are not a letter, a digit or F1-F24. */
const GS_KEYS = {
  8: 'Backspace', 9: 'Tab', 13: 'Enter', 16: 'Shift', 17: 'Ctrl', 18: 'Alt', 19: 'Pause', 20: 'Caps Lock', 27: 'Esc', 32: 'Space', 33: 'Page Up', 34: 'Page Down', 35: 'End', 36: 'Home',
  37: 'Left arrow', 38: 'Up arrow', 39: 'Right arrow', 40: 'Down arrow', 44: 'Print Screen', 45: 'Insert', 46: 'Delete',
};
/* An Xbox-type controller, in the order the system gives its buttons. */
const GS_PAD = ['D-pad up', 'D-pad down', 'D-pad left', 'D-pad right', 'Menu button', 'View button', 'Left stick (press)', 'Right stick (press)', 'LB', 'RB', 'A', 'B', 'X', 'Y'];
const GS_PAD_AXES = ['Left stick, sideways', 'Left stick, up and down', 'Right stick, sideways', 'Right stick, up and down', 'LT', 'RT'];
