-- Deterministic JSON encoder (object keys sorted, numbers as %.17g).
-- Verbatim copy of the encoder in sim/oracle/lua/harness.lua, so that the
-- Rust oracle's `canon::from_lua` consumes our dumps unchanged.
local json = {}
local function esc(s)
  return (s:gsub('[%c"\\]', function(c)
    if c == '"' then return '\\"' elseif c == '\\' then return '\\\\'
    elseif c == '\n' then return '\\n' else return string.format('\\u%04x', c:byte()) end
  end))
end
-- What the game leaves nil, written as null (a table key cannot hold nil).
json.null = setmetatable({}, {__tostring = function() return 'null' end})
local function enc(v, out)
  local t = type(v)
  if t == 'nil' or v == json.null then out[#out+1] = 'null'
  elseif t == 'boolean' then out[#out+1] = v and 'true' or 'false'
  elseif t == 'number' then
    if v ~= v then out[#out+1] = '"nan"'
    elseif v == math.huge then out[#out+1] = '"inf"'
    elseif v == -math.huge then out[#out+1] = '"-inf"'
    else out[#out+1] = string.format('%.17g', v) end
  elseif t == 'string' then out[#out+1] = '"'..esc(v)..'"'
  elseif t == 'table' then
    if v.__array or v[1] ~= nil or next(v) == nil then
      out[#out+1] = '['
      for i = 1, #v do if i > 1 then out[#out+1] = ',' end enc(v[i], out) end
      out[#out+1] = ']'
    else
      local keys = {}
      for k in pairs(v) do keys[#keys+1] = tostring(k) end
      table.sort(keys)
      out[#out+1] = '{'
      for i, k in ipairs(keys) do
        if i > 1 then out[#out+1] = ',' end
        out[#out+1] = '"'..esc(k)..'":'
        local val = v[k]; if val == nil then val = v[tonumber(k)] end
        enc(val, out)
      end
      out[#out+1] = '}'
    end
  else out[#out+1] = '"<'..t..'>"' end
end
function json.encode(v) local out = {} enc(v, out) return table.concat(out) end
-- Small JSON decoder for the client -> mod command protocol. The encoder
-- above stays byte-for-byte identical for state dumps.
local function decode_error(text, pos, msg)
  error(string.format("json: %s at byte %d", msg, pos), 0)
end

local function skip_ws(text, pos)
  local _, e = text:find("^[ \t\r\n]*", pos)
  return (e or pos - 1) + 1
end

local function parse_string(text, pos)
  local out = {}
  local i = pos + 1
  local len = #text
  while i <= len do
    local c = text:sub(i, i)
    if c == '"' then
      return table.concat(out), i + 1
    elseif c == '\\' then
      i = i + 1
      if i > len then decode_error(text, i, "unterminated escape") end
      local e = text:sub(i, i)
      if e == '"' or e == '\\' or e == '/' then out[#out + 1] = e
      elseif e == 'b' then out[#out + 1] = '\b'
      elseif e == 'f' then out[#out + 1] = '\f'
      elseif e == 'n' then out[#out + 1] = '\n'
      elseif e == 'r' then out[#out + 1] = '\r'
      elseif e == 't' then out[#out + 1] = '\t'
      elseif e == 'u' then
        local hex = text:sub(i + 1, i + 4)
        if #hex ~= 4 or not hex:match("^%x%x%x%x$") then decode_error(text, i, "bad unicode escape") end
        local cp = tonumber(hex, 16)
        if cp < 0x80 then out[#out + 1] = string.char(cp)
        elseif cp < 0x800 then
          out[#out + 1] = string.char(0xC0 + math.floor(cp / 0x40), 0x80 + (cp % 0x40))
        else
          out[#out + 1] = string.char(0xE0 + math.floor(cp / 0x1000), 0x80 + (math.floor(cp / 0x40) % 0x40), 0x80 + (cp % 0x40))
        end
        i = i + 4
      else decode_error(text, i, "unknown escape") end
      i = i + 1
    else
      local next_quote = text:find('["\\]', i)
      if not next_quote then decode_error(text, i, "unterminated string") end
      out[#out + 1] = text:sub(i, next_quote - 1)
      i = next_quote
    end
  end
  decode_error(text, i, "unterminated string")
end

local parse_value

local function parse_array(text, pos)
  local arr = {__array = true}
  local i = skip_ws(text, pos + 1)
  if text:sub(i, i) == ']' then return arr, i + 1 end
  while true do
    local v
    v, i = parse_value(text, i)
    arr[#arr + 1] = v
    i = skip_ws(text, i)
    local c = text:sub(i, i)
    if c == ',' then i = skip_ws(text, i + 1)
    elseif c == ']' then return arr, i + 1
    else decode_error(text, i, "expected ',' or ']'") end
  end
end

local function parse_object(text, pos)
  local obj = {}
  local i = skip_ws(text, pos + 1)
  if text:sub(i, i) == '}' then return obj, i + 1 end
  while true do
    if text:sub(i, i) ~= '"' then decode_error(text, i, "expected object key") end
    local key
    key, i = parse_string(text, i)
    i = skip_ws(text, i)
    if text:sub(i, i) ~= ':' then decode_error(text, i, "expected ':'") end
    i = skip_ws(text, i + 1)
    local val
    val, i = parse_value(text, i)
    obj[key] = val
    i = skip_ws(text, i)
    local c = text:sub(i, i)
    if c == ',' then i = skip_ws(text, i + 1)
    elseif c == '}' then return obj, i + 1
    else decode_error(text, i, "expected ',' or '}'") end
  end
end

parse_value = function(text, pos)
  local i = skip_ws(text, pos)
  local c = text:sub(i, i)
  if c == '"' then return parse_string(text, i)
  elseif c == '[' then return parse_array(text, i)
  elseif c == '{' then return parse_object(text, i)
  elseif text:sub(i, i + 3) == 'true' then return true, i + 4
  elseif text:sub(i, i + 4) == 'false' then return false, i + 5
  elseif text:sub(i, i + 3) == 'null' then return json.null, i + 4
  end
  local num = text:match("^-?%d+%.?%d*[eE]?[+-]?%d*", i)
  if num and #num > 0 then
    local v = tonumber(num)
    if not v then decode_error(text, i, "bad number") end
    return v, i + #num
  end
  decode_error(text, i, "unexpected character")
end

function json.decode(text)
  if type(text) ~= 'string' then error("json: expected string", 0) end
  local v, i = parse_value(text, 1)
  i = skip_ws(text, i)
  if i <= #text then decode_error(text, i, "trailing data") end
  return v
end

return json
