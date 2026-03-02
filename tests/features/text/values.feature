Feature: Cleaning each value

  Scenario Outline: A value without the spaces around it
    When the value <value> is cleaned as "cp1252"
    Then the result is <clean>
    And the fixes are []

    Examples:
      | value                | clean          |
      | " x "                | "x"            |
      | "\\ty\\xa0"          | "y"            |
      | "  "                 | None           |
      | ""                   | None           |
      | "a b"                | "a b"          |
      | "\\u200b\\ufeffé\\u3000" | "é"        |
      | "Привет"             | "Привет"       |

  Scenario Outline: A value without NUL, and mojibake repaired, each a fix
    When the value <value> is cleaned as "cp1252"
    Then the result is <clean>
    And the fixes are <fixes>

    Examples:
      | value     | clean    | fixes                                                         |
      | "x\\x00y" | "xy"     | [["unreadable", "NUL characters removed"]]                    |
      | "\\x00"   | None     | [["unreadable", "NUL characters removed"]]                    |
      | "cafÃ©"   | "café"   | [["encoding", "utf-8 that was read as cp1252 read as utf-8"]] |
      | "prÃ©nom" | "prénom" | [["encoding", "utf-8 that was read as cp1252 read as utf-8"]] |

  Scenario: Bytes in a value that aren't UTF-8 are read as the other encoding
    When the value "Jos\udce9 Zoë" is cleaned as "cp1252"
    Then the result is "José Zoë"
    And the fixes are [["encoding", "read as cp1252, not as utf-8"]]

  Scenario: Bytes in a value that the other encoding hasn't either are replaced
    When the value "été \udcc3\udc81\udc81" is cleaned as "cp1252"
    Then the result starts with "été "
    And the result has "\ufffd"
    And the fixes are [["encoding", "read as cp1252, not as utf-8"], ["unreadable", "characters that are no cp1252 replaced by \ufffd"]]

  Scenario: Half of an emoji is replaced
    When the value "a\ud83d" is cleaned as "cp1252"
    Then the result is "a\ufffd"
    And the fixes are [["unreadable", "unreadable characters replaced by \ufffd"]]

  Scenario Outline: The spaces around a value are trimmed, those that can't be seen too
    When the value <value> is trimmed
    Then the result is <trimmed>

    Examples:
      | value                                  | trimmed |
      | "\\xa0a\\xa0"                          | "a"     |
      | "\\x1c\\x1d\\x1e\\x1fa\\x85"           | "a"     |
      | "\\u2000\\u200aa\\u2028\\u2029"        | "a"     |
      | "\\u202fa\\u205f\\u3000"               | "a"     |
      | "\\u200ba\\u2060\\ufeff"               | "a"     |
      | "\\r\\n\\ta b\\v\\f"                   | "a b"   |
      | "\\u3001a"                             | "\\u3001a" |

  Scenario Outline: Text that is right is left alone
    When the mojibake is taken out of <text>
    Then the result is <text>

    Examples:
      | text     |
      | "café"   |
      | "NÃO"    |
      | "Ærø"    |
      | "Привет" |
      | "日本"   |
      | "€5"     |

  Scenario Outline: Text read as Latin-1 that was UTF-8 is repaired
    When the mojibake is taken out of <text> misread as <wrongly>
    Then the result is <text>

    Examples:
      | text     | wrongly |
      | "café"   | latin-1 |
      | "NÃO"    | latin-1 |
      | "Ærø"    | latin-1 |
      | "Привет" | latin-1 |
      | "日本"   | latin-1 |
      | "€5"     | latin-1 |
      | "café"   | cp1252  |
      | "€5"     | cp1252  |
