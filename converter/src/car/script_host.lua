-- The world a CSP car physics script sees while the converter measures it
-- (car::script). Written from the public CSP Lua SDK documentation
-- (ac_car_cphys); nothing of CSP's own code is here.
--
-- The car runs straight ahead (+z) over flat ground at y = 0, at a set speed
-- and height, with set pedals. What the script does to it (forces, wheel
-- torques, boost, engine torque) is kept in HOST for the converter to read.

local HOST = ...
HOST.unknown = {}

-- 5.4 -> LuaJIT names
unpack = unpack or table.unpack
math.pow = math.pow or function(a, b) return a ^ b end
math.atan2 = math.atan2 or function(y, x) return math.atan(y, x) end
math.ldexp = math.ldexp or function(m, e) return m * 2 ^ e end
math.log10 = math.log10 or function(x) return math.log(x, 10) end
table.getn = table.getn or function(t) return #t end

-- LuaJIT's bit library (32-bit, signed results)
do
  local function u(x) return math.tointeger(math.floor(x) % 0x100000000) end
  local function s(x)
    x = x & 0xffffffff
    return x >= 0x80000000 and x - 0x100000000 or x
  end
  local function fold(f)
    return function(a, ...)
      local r = u(a)
      for _, b in ipairs { ... } do r = f(r, u(b)) end
      return s(r)
    end
  end
  bit = {
    tobit = function(x) return s(u(x)) end,
    band = fold(function(a, b) return a & b end),
    bor = fold(function(a, b) return a | b end),
    bxor = fold(function(a, b) return a ~ b end),
    bnot = function(x) return s(~u(x)) end,
    lshift = function(x, n) return s(u(x) << (n & 31)) end,
    rshift = function(x, n) return s(u(x) >> (n & 31)) end,
    arshift = function(x, n) return s(s(u(x)) >> (n & 31) | (s(u(x)) < 0 and ~(0xffffffff >> (n & 31)) or 0)) end,
    rol = function(x, n) n = n & 31 return s(u(x) << n | u(x) >> (32 - n)) end,
    ror = function(x, n) n = n & 31 return s(u(x) >> n | u(x) << (32 - n)) end,
  }
end

-- vectors ------------------------------------------------------------------
local function vector(names)
  local n = #names
  local M, F = {}, {}
  local function new(...)
    local v, a = {}, { ... }
    for i = 1, n do v[names[i]] = a[i] or (a[1] and #a == 1 and type(a[1]) == 'number' and a[1]) or 0 end
    return setmetatable(v, M)
  end
  local function each(a, b, f, out)
    local r = out or new()
    for i = 1, n do
      local k = names[i]
      r[k] = f(type(a) == 'table' and a[k] or a, type(b) == 'table' and b[k] or b)
    end
    return r
  end
  local add = function(x, y) return x + y end
  local sub = function(x, y) return x - y end
  local mul = function(x, y) return x * y end
  local div = function(x, y) return x / y end
  M.__index = F
  M.__add = function(a, b) return each(a, b, add) end
  M.__sub = function(a, b) return each(a, b, sub) end
  M.__mul = function(a, b) return each(a, b, mul) end
  M.__div = function(a, b) return each(a, b, div) end
  M.__unm = function(a) return each(a, -1, mul) end
  M.__len = function(a) return a:length() end
  M.__eq = function(a, b)
    for i = 1, n do if a[names[i]] ~= b[names[i]] then return false end end
    return true
  end
  function F:clone() return each(self, 0, add) end
  function F:set(a, ...)
    if type(a) == 'table' then return each(a, 0, add, self) end
    local v = { a, ... }
    for i = 1, n do self[names[i]] = v[i] or a end
    return self
  end
  function F:add(b, out) return each(self, b, add, out or self) end
  function F:sub(b, out) return each(self, b, sub, out or self) end
  function F:mul(b, out) return each(self, b, mul, out or self) end
  function F:div(b, out) return each(self, b, div, out or self) end
  function F:scale(k, out) return each(self, k, mul, out or self) end
  function F:addScaled(b, k, out) return each(self, b * k, add, out or self) end
  function F:dot(b)
    local s = 0
    for i = 1, n do s = s + self[names[i]] * b[names[i]] end
    return s
  end
  function F:lengthSquared() return self:dot(self) end
  function F:length() return math.sqrt(self:dot(self)) end
  function F:distance(b) return (self - b):length() end
  function F:normalize(out)
    local l = self:length()
    return each(self, l > 0 and 1 / l or 0, mul, out or self)
  end
  function F:unpack()
    local v = {}
    for i = 1, n do v[i] = self[names[i]] end
    return table.unpack(v)
  end
  F.new = function(...) return new(...) end
  return new, F
end

local vec3F
vec2 = vector { 'x', 'y' }
vec3, vec3F = vector { 'x', 'y', 'z' }
vec4 = vector { 'x', 'y', 'z', 'w' }
rgb = vector { 'r', 'g', 'b' }
rgbm = vector { 'r', 'g', 'b', 'mult' }
function vec3F:cross(b, out)
  return (out or self):set(self.y * b.z - self.z * b.y, self.z * b.x - self.x * b.z, self.x * b.y - self.y * b.x)
end

-- math ---------------------------------------------------------------------
math.nan = 0 / 0
math.NaN = math.nan
function math.isnan(x) return x ~= x end
function math.isNaN(x) return x ~= x end
function math.clamp(x, a, b) return math.min(math.max(x, a), b) end
math.clampN = math.clamp
function math.saturate(x) return math.clamp(x, 0, 1) end
math.saturateN = math.saturate
function math.sign(x) return x > 0 and 1 or x < 0 and -1 or 0 end
function math.lerp(a, b, m) return a * (1 - m) + b * m end
function math.lerpInvSat(v, a, b) return math.saturate((v - a) / (b - a)) end
function math.remap(v, a, b, c, d) return (v - a) * (d - c) / (b - a) + c end
function math.smoothstep(x) return x * x * (3 - 2 * x) end
function math.smootherstep(x) return x * x * x * (x * (x * 6 - 15) + 10) end
function math.round(x, d)
  local k = 10 ^ (d or 0)
  return math.floor(x * k + 0.5) / k
end
function math.dot(a, b) return a:dot(b) end
function math.cross(a, b) return a:clone():cross(b) end
function math.normalize(a) return a:clone():normalize() end
function math.distance(a, b) return a:distance(b) end
-- "lag" is the share kept per frame of a 60 Hz game
function math.lagMult(lag, dt) return math.saturate((1 - lag) * dt * 60) end
function math.applyLag(v, target, lag, dt) return v + (target - v) * math.lagMult(lag, dt) end

-- class('Name'[, parent]) with initialize(), called to make one ---------------
function class(name, parent)
  local C = { __name = name, __className = name }
  C.__index = C
  if type(parent) ~= 'table' then parent = nil end
  setmetatable(C, {
    __index = parent,
    __call = function(_, ...)
      local o = setmetatable({}, C)
      if o.initialize then o:initialize(...) end
      return o
    end,
  })
  C.super = parent
  function C.subclass(_, n) return class(n, C) end
  return C
end

-- anything the converter has no meaning for ----------------------------------
-- a value that can be indexed and called without end, and does nothing
local ANY = {}
setmetatable(ANY, {
  __index = function() return ANY end,
  __newindex = function() end,
  __call = function() return ANY end,
})
local function lenient(prefix)
  return {
    __index = function(_, k)
      if type(k) == 'string' then HOST.unknown[prefix .. k] = true end
      return nil
    end,
  }
end

-- the car --------------------------------------------------------------------
local V0 = function() return vec3(0, 0, 0) end
local wheels, cwheels = {}, {}
for i = 0, 3 do
  wheels[i] = {
    index = i, angularSpeed = 0, slipAngle = 0, slipRatio = 0, ndSlip = 0, load = 0, loadK = 1,
    shaftVelocity = 0, feedbackTorque = 0, brakeTorque = 0, tyreRadius = 0.3, rimRadius = 0.2,
    suspensionTravel = 0, tyrePressure = 26, tyreCoreTemperature = 80, tyreOptimumTemperature = 80,
    electricTorque = 0, surfaceGrip = 1, surfaceValidTrack = true, isBlown = false,
    position = V0(), contactPoint = V0(), contactNormal = vec3(0, 1, 0), look = vec3(0, 0, 1), up = vec3(0, 1, 0),
    velocity = V0(),
  }
  -- a wheel's fields are numbers: one not listed reads 0
  setmetatable(wheels[i], { __index = function(_, k)
    HOST.unknown['wheel.' .. tostring(k)] = true
    return 0
  end })
  cwheels[i] = wheels[i]
end
local inputs = setmetatable({}, { __index = function() return 0 end })
cphys = setmetatable({
  gas = 0, brake = 0, clutch = 1, handbrake = 0, steer = 0, gear = 3, requestedGearIndex = 3, rpm = 6000,
  rpmLimit = 9000, speedKmh = 0, localVelocity = V0(), localAngularVelocity = V0(), gForces = V0(),
  ambientTemperature = 20, waterTemperature = 85, airDensity = 1.2, engineLifeLeft = 1000, engineTorque = 0,
  gearUp = false, gearDown = false, ffb = 0, controllerInputs = inputs, scriptControllerInputs = inputs,
  gearsFinalRatio = 4, fuelConsumption = 0, areControlsLocked = false, absMode = 0, tractionControlMode = 0,
  drivetrainRootVelocity = 0, drivetrainDriveVelocity = 0, engineAirConditionMultiplier = 1,
  damageLevel = setmetatable({}, { __index = function() return 0 end }),
  position = V0(), up = vec3(0, 1, 0), look = vec3(0, 0, 1), side = vec3(1, 0, 0), wheels = cwheels,
}, lenient('ac.accessCarPhysics().'))
car = setmetatable({
  index = 0, name = HOST.car, id = HOST.car, isInPit = false, isInPitlane = false, isActive = true, isConnected = true,
  isUserControlled = true, isAIControlled = false, focused = true, position = V0(), up = vec3(0, 1, 0),
  look = vec3(0, 0, 1), side = vec3(1, 0, 0), velocity = V0(), localVelocity = V0(), localAngularVelocity = V0(),
  angularVelocity = V0(), acceleration = vec3(0, 1, 0), speedKmh = 0, speedMs = 0, gas = 0, brake = 0, clutch = 0,
  handbrake = 0, steer = 0, gear = 2, engagedGear = 2, rpm = 6000, rpmLimiter = 9000, lapCount = 0, lapTimeMs = 0,
  previousLapTimeMs = 0, bestLapTimeMs = 0, mass = HOST.mass, fuel = 30, maxFuel = 60, wheels = wheels, wheelsOutside = 0,
  turboBoost = 0, turboCount = 0, engineLifeLeft = 1000, waterTemperature = 85, oilTemperature = 90, oilPressure = 5,
  exhaustTemperature = 400, batteryVoltage = 14, drivetrainPower = 0, drivetrainTorque = 0, distanceDrivenTotalKm = 0,
  distanceDrivenSessionKm = 0, splinePosition = 0, kersCharge = 1, kersInput = 0, damage = setmetatable({}, { __index = function() return 0 end }),
  cgHeight = 0.5, graphicsOffset = vec3(0, HOST.offset, 0), headlightsActive = false, extraA = false, extraB = false,
  extraC = false, extraD = false, extraE = false, extraF = false,
}, lenient('car.'))
sim = setmetatable({
  dt = 1 / 333, ambientTemperature = 20, roadTemperature = 25, time = 0, gameTime = 0, frame = 0, isPaused = false,
  isReplayActive = false, isInMainMenu = false, isOnlineRace = false, windSpeedKmh = 0, windDirectionDeg = 0,
  windVelocityKmh = vec2(0, 0), carsCount = 1, focusedCar = 0, raceSessionType = 1, rainIntensity = 0, rainWetness = 0,
  rainWater = 0, isSessionStarted = true, timeToSessionStart = -1, physicsLate = 0, trackLengthM = 5000,
}, lenient('sim.'))

-- what the script does -------------------------------------------------------
local function clear()
  HOST.force, HOST.moment = V0(), V0()
  HOST.torque = { [0] = 0, 0, 0, 0 }
end
clear()
HOST.boost = {}
HOST.buttons = {}
HOST.down = {}

local known = {
  Wheel = { FrontLeft = 0, FrontRight = 1, RearLeft = 2, RearRight = 3, Front = 12, Rear = 48, Left = 20, Right = 40, All = 60 },
}
local function wheels_of(w)
  if w == 12 then return { 0, 1 } elseif w == 48 then return { 2, 3 } elseif w == 20 then return { 0, 2 }
  elseif w == 40 then return { 1, 3 } elseif w == 60 then return { 0, 1, 2, 3 } end
  return { w }
end
function known.addForce(p, _, f, _)
  -- the car's axes are the world's here; only a world position has to come back to the car
  HOST.force:add(f)
  HOST.moment:add(p:clone():cross(f))
end
function known.addElectricTorque(w, t, over)
  for _, i in ipairs(wheels_of(w)) do HOST.torque[i] = (over and 0 or HOST.torque[i]) + t end
  HOST.electric = true
end
function known.overrideTurboBoost(i, b)
  HOST.boost[i] = b
end
function known.overrideEngineTorque(t)
  HOST.engine_torque = t == t and t or nil
end
function known.setExtraTorque(t) HOST.extra_torque = t end
function known.setWingGain(i, cd, cl) HOST.wing_gain = true end
function known.accessCarPhysics() return cphys end
function known.getCarPhysics() return cphys end
function known.getCar() return car end
function known.getSim() return sim end
function known.getSimState() return sim end
function known.getCarID() return HOST.car end
function known.getCarName() return HOST.car end
function known.getAirPressure() return 101.325 end
function known.getPatchVersion() return '0.2.11' end
function known.getPatchVersionCode() return 3465 end
function known.isControllerGearUpPressed() return false end
function known.isControllerGearDownPressed() return false end
function known.connect() return setmetatable({}, { __index = function() return 0 end }) end
function known.load() return nil end
function known.getScriptSetupValue(id) return HOST.setup[id] end
function known.ControlButton(id)
  id = tostring(id)
  HOST.buttons[id] = true
  local b, was, on = {}, false, { p = {}, r = {} }
  function b:down() return HOST.down[id] == true end
  function b:pressed() return HOST.down[id] == true and HOST.first == true end
  function b:released() return false end
  function b:configured() return true end
  function b:boundTo() return nil end
  function b:setAlwaysActive() return b end
  function b:setDisabled() return b end
  function b:onPressed(f) on.p[#on.p + 1] = f return b end
  function b:onReleased(f) on.r[#on.r + 1] = f return b end
  HOST.watch[#HOST.watch + 1] = function()
    local now = b:down()
    if now ~= was then for _, f in ipairs(now and on.p or on.r) do f() end end
    was = now
  end
  return b
end
HOST.watch = {}
local function lut11()
  local L, pts = {}, {}
  function L:add(x, y)
    pts[#pts + 1] = { x, y }
    table.sort(pts, function(a, b) return a[1] < b[1] end)
    return L
  end
  function L:get(x)
    if #pts == 0 then return 0 end
    if x <= pts[1][1] then return pts[1][2] end
    for i = 2, #pts do
      if x <= pts[i][1] then
        local a, b = pts[i - 1], pts[i]
        return b[1] > a[1] and a[2] + (b[2] - a[2]) * (x - a[1]) / (b[1] - a[1]) or b[2]
      end
    end
    return pts[#pts][2]
  end
  return L
end
known.DataLUT11 = setmetatable({
  parse = function(t)
    local l = lut11()
    for x, y in tostring(t):gmatch('([-+.%deE]+)%s*[|=]%s*([-+.%deE]+)') do l:add(tonumber(x), tonumber(y)) end
    return l
  end,
}, { __call = function() return lut11() end })
known.DataLUT11.carData = function(_, f) return known.DataLUT11.parse(HOST.lut(f) or '') end
ac = setmetatable(known, {
  __index = function(_, k)
    HOST.unknown['ac.' .. tostring(k)] = true
    return ANY
  end,
})
physics = setmetatable({
  raycastTrack = function(p, d, len)
    if d.y >= -1e-6 then return -1 end
    local t = p.y / -d.y
    return t >= 0 and t <= len and t or -1
  end,
}, { __index = function(_, k)
  HOST.unknown['physics.' .. tostring(k)] = true
  return ANY
end })
ui, render, web, io = ANY, ANY, nil, nil
script = {}
print = function() end
os = { clock = function() return sim.time / 1000 end, time = function() return 1700000000 end, date = function() return '' end,
  preciseClock = function() return sim.time / 1000 end }
try = function(f, c) local ok, e = pcall(f) if not ok and c then c(e) end end
setTimeout, setInterval, clearInterval = function() return 0 end, function() return 0 end, function() end

-- a step ---------------------------------------------------------------------
-- speed m/s, gas 0..1, h = the model's origin over the ground (m), buttons;
-- steer -1..1 (+ right) with what the car does under it: side speed (m/s, +
-- right), yaw rate (rad/s, + right) and the axles' slip angles (rad)
HOST.inputs = inputs
function HOST.tick(dt, speed, gas, clutch, h, radius, load, steer, side, yaw, slip_f, slip_r)
  clear()
  -- a car is never quite still in the game (atan(vx / vz) is no number at 0)
  speed = math.max(speed, 0.01)
  for _, c in ipairs { car, cphys } do
    c.gas, c.speedKmh = gas, speed * 3.6
    c.localVelocity:set(-side, 0, speed)  -- AC's x is the car's left
    c.localAngularVelocity:set(0, -yaw, 0)
    c.position.y = h
  end
  cphys.steer, car.steer = steer, steer * HOST.lock
  -- the physics' clutch is 1 when engaged (foot off); the car's is the pedal
  cphys.clutch, car.clutch = clutch, 1 - clutch
  car.speedMs = speed
  car.velocity:set(0, 0, speed)
  sim.time = sim.time + dt * 1000
  sim.gameTime, sim.frame = sim.time / 1000, sim.frame + 1
  for i = 0, 3 do
    local w = wheels[i]
    w.shaftVelocity, w.angularSpeed = speed / radius[i + 1], speed / radius[i + 1]
    w.load, w.tyreRadius = load, radius[i + 1]
    w.slipAngle = i < 2 and slip_f or slip_r
  end
  for _, f in ipairs(HOST.watch) do f() end
  if script.update then script.update(dt) end
  -- the tyre's reaction, against what drives it
  for i = 0, 3 do
    wheels[i].feedbackTorque = -HOST.torque[i]
    wheels[i].fx = -HOST.torque[i] / radius[i + 1]
  end
end
