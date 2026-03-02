Feature: Finding the encoding of a file

  Scenario Outline: The encoding is found from the names in it
    Given the text "name,city\n" in "utf-8"
    And the text <names> in "<encoding>"
    When its encoding is found
    Then the encoding is "<encoding>"

    Examples:
      | encoding | names                                                    |
      | cp1252   | "André,Orléans\\nJosé,Málaga\\nFrançois,Besançon\\n"     |
      | cp1252   | "José,Málaga\\n"                                         |
      | cp1252   | "Jürgen,Köln\\nJörg,Düsseldorf\\nBärbel,München\\n"      |
      | cp1250   | "Łukasz,Łódź\\nŻaneta,Kraków\\nMichał,Gdańsk\\n"         |
      | cp1251   | "Иванов,Москва\\n"                                       |
      | koi8-r   | "Иванов,Москва\\nПетров,Тула\\n"                         |
      | cp1253   | "Γιώργος,Αθήνα\\nΜαρία,Πάτρα\\n"                         |
      | cp1255   | "משה,חיפה\\nדוד,אשדוד\\n"                                |
      | cp1256   | "محمد,القاهرة\\nأحمد,بغداد\\n"                           |
      | gb18030  | "张伟,北京\\n王芳,上海\\n"                               |
      | cp932    | "田中,東京\\n鈴木,大阪\\n"                               |
      | cp949    | "김철수,서울\\n이영희,부산\\n"                           |

  Scenario Outline: A byte order mark or the zeros of UTF-16 tell the encoding
    Given the text "id,name\n1,Zoë\n2,Łukasz\n" in "<written>"
    When its encoding is found
    Then the encoding is "<found>"

    Examples:
      | written   | found     |
      | utf-16    | utf-16    |
      | utf-32    | utf-32    |
      | utf-16-le | utf-16-le |
      | utf-16-be | utf-16-be |
      | utf-8-sig | utf-8     |

  Scenario: An empty file is UTF-8
    Given the bytes b""
    When its encoding is found
    Then the encoding is "utf-8" with other "cp1252"

  Scenario: A file of seven bytes is too short to tell UTF-16 by its zeros
    Given the bytes b"a\x00b\x00c\x00d"
    When its encoding is found
    Then the encoding is "utf-8"

  Scenario: Mostly UTF-8, with a few lines that are not
    Given the text "name\nAndré\nOrléans\nMálaga\nZoë\nKöln\n" in "utf-8"
    And the text "José,Málaga\nFrançois,Besançon\n" in "cp1252"
    When its encoding is found
    Then the encoding is "utf-8" with other "cp1252"

  Scenario: The encoding of a large file is found from pieces all over it
    Given pieces of 1001 bytes, 8 of them
    And the text "1,Smith,London\n" in "ascii", 20000 times
    And the text "Иванов,Москва\nПетров,Тула\n" in "cp1251", 5000 times
    And the text "1,Smith,London\n" in "ascii", 20000 times
    When its encoding is found with its size
    Then the encoding is "cp1251"
    And at most 8008 bytes were read

  Scenario: A packed file can only be judged by its start
    Given pieces of 1001 bytes, 8 of them
    And the text "1,Smith,London\n" in "ascii", 20000 times
    And the text "Иванов,Москва\nПетров,Тула\n" in "cp1251", 5000 times
    And the text "1,Smith,London\n" in "ascii", 20000 times
    When its encoding is found
    Then the encoding is "utf-8" with other "cp1252"

  Scenario Outline: A character cut at the end of a piece is no other encoding
    Given pieces of 1001 bytes, 8 of them
    And the text <word> in "utf-8", 20000 times
    When its encoding is found <how>
    Then the encoding is "utf-8" with other "cp1252"

    Examples:
      | word        | how            |
      | "Köln\\n"   | with its size  |
      | "Köln "     | with its size  |
      | "Москва\\n" | with its size  |
      | "Москва "   | with its size  |
      | "東京都\\n" | with its size  |
      | "東京都 "   | with its size  |
      | "😀\\n"     | with its size  |
      | "😀 "       | with its size  |
      | "Köln\\n"   | from its start |
      | "東京都 "   | from its start |
      | "😀 "       | from its start |

  Scenario Outline: What a file declares counts where its encoding is a guess
    Given the encoding "<name>" with other "<other>" was found
    When it declares "<declared>"
    Then the encoding is "<fixed>" with other "<fixed_other>"

    Examples:
      | name    | other  | declared     | fixed   | fixed_other |
      | utf-8   | cp1252 | windows-1251 | utf-8   | cp1251      |
      | utf-8   | cp1252 | utf-16       | utf-8   | cp1252      |
      | utf-8   | cp1250 | windows-1251 | utf-8   | cp1250      |
      | utf-8   | cp1252 | UTF8         | utf-8   | cp1252      |
      | utf-8   | cp1252 | klingon      | utf-8   | cp1252      |
      | utf-8   | cp1252 | ISO-8859-1   | utf-8   | cp1252      |
      | cp1251  | cp1251 | utf-8        | utf-8   | cp1251      |
      | cp1252  | cp1252 | latin1       | cp1252  | cp1252      |
      | cp1252  | cp1252 | koi8-r       | koi8-r  | koi8-r      |
      | utf-16  | cp1252 | windows-1251 | utf-16  | cp1252      |

  Scenario: A person is shown the likely encodings, each with a preview
    Given the text "a,b\nJosé,Málaga\n" in "cp1252"
    When the choices of encodings are made
    Then the result is [{"encoding": "cp1252", "preview": "a,b\nJosé,Málaga\n"}, {"encoding": "utf-8", "preview": "a,b\nJos\ufffd,M\ufffdlaga\n"}, {"encoding": "cp1250", "preview": "a,b\nJosé,Málaga\n"}]

  Scenario: A wide file has one choice, without its byte order mark
    Given the text "a,b\n" in "utf-16"
    When the choices of encodings are made
    Then the result is [{"encoding": "utf-16", "preview": "a,b\n"}]

  Scenario: The likely encodings are of the words that are not UTF-8
    Given the text "Москва " in "utf-8"
    And the text "Иванов,Москва\nПетров,Тула\n" in "cp1251"
    When the likely encodings are told
    Then the result is ["cp1251"]

  Scenario Outline: What a file declares counts for nothing when it can't be: <declared>
    Given the encoding "<name>" with other "<other>" was found
    When it declares "<declared>"
    Then the encoding is "<name>" with other "<other>"

    Examples:
      | name   | other  | declared       |
      | utf-8  | cp1252 | rot13          |
      | utf-8  | cp1252 | base64         |
      | utf-8  | cp1252 | zlib           |
      | utf-8  | cp1252 | idna           |
      | utf-8  | cp1252 | punycode       |
      | utf-8  | cp1252 | undefined      |
      | utf-8  | cp1252 | utf-7          |
      | utf-8  | cp1252 | unicode_escape |
      | utf-8  | cp1252 | cp037          |
      | cp1251 | cp1251 | utf-16         |
      | cp1251 | cp1251 | hex            |
      | utf-8  | cp1252 | utf-ü          |

  Scenario: Finding the encoding of bytes that are no text takes little memory
    Given the bytes b"\xff" * 4000000
    When its encoding is found with its size, in less than 30 MB
    Then the encoding is "cp1251"
