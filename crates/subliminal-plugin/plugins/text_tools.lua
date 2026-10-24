-- Built-in text tools, written against the same plugin API available to users.
-- See docs/PLUGINS.md for the full API reference.

local function selected_line_block(view)
  local s = view:sel()[1]
  local a, b = math.min(s.a, s.b), math.max(s.a, s.b)
  if a == b then
    return 0, view:size()
  end
  local first = view:line_range(a)
  local _, last = view:line_range(b)
  return first, last
end

local function split_lines(text)
  local lines = {}
  for line in (text .. "\n"):gmatch("(.-)\n") do
    lines[#lines + 1] = line
  end
  return lines
end

subliminal.command("insert_date", "Insert: Date and Time", function(view)
  local stamp = os.date("%Y-%m-%d %H:%M:%S")
  local sels = view:sel()
  -- Work backwards so earlier positions stay valid.
  for i = #sels, 1, -1 do
    local s = sels[i]
    view:replace(math.min(s.a, s.b), math.max(s.a, s.b), stamp)
  end
end)

subliminal.command("unique_lines", "Lines: Remove Duplicates", function(view)
  local a, b = selected_line_block(view)
  local seen, out = {}, {}
  for _, line in ipairs(split_lines(view:substr(a, b))) do
    if not seen[line] then
      seen[line] = true
      out[#out + 1] = line
    end
  end
  view:replace(a, b, table.concat(out, "\n"))
end)

subliminal.command("reverse_lines", "Lines: Reverse", function(view)
  local a, b = selected_line_block(view)
  local lines = split_lines(view:substr(a, b))
  local out = {}
  for i = #lines, 1, -1 do
    out[#out + 1] = lines[i]
  end
  view:replace(a, b, table.concat(out, "\n"))
end)

subliminal.command("count_words", "Selection: Count Words", function(view)
  local text = ""
  for _, s in ipairs(view:sel()) do
    text = text .. " " .. view:substr(math.min(s.a, s.b), math.max(s.a, s.b))
  end
  local scope = "selection"
  if text:match("^%s*$") then
    text = view:text()
    scope = "file"
  end
  local words = 0
  for _ in text:gmatch("%S+") do
    words = words + 1
  end
  subliminal.status(string.format("%d words in %s", words, scope))
end)

subliminal.command("copy_file_path", "File: Copy Path", function(view)
  local path = view:file_name()
  if path then
    subliminal.set_clipboard(path)
    subliminal.status("Copied " .. path)
  else
    subliminal.status("This buffer has not been saved yet")
  end
end)
