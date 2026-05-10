Feature: How a CSV file is written is found, or said
  What isn't given of the separator, quotes and escape is found in the file, and given
  back in what was found, so a form can show it.

  Scenario: Spaces in every row are no separator
    Given a file "users.csv" made of "login;mail;phone\n" + rows("user{n};user{n}@example.org;+1 202 555 01{n}\n", 0, 29)
    When it is read
    Then found "delimiter" is ";"
    And the value 0 of "phone" in "users" is "+1 202 555 010"

  Scenario: Inches in a file whose every option is given
    Given a file "a.csv" holding 'id,size,note\n1,5" tall,a\n2,6 ft,"b, c"\n3,7" long,d\n4,8 ft,e\n'
    When it is read with {"delimiter": ",", "quotechar": "\"", "encoding": "utf-8"}
    Then the column "size" of "a" is ["5\" tall", "6 ft", "7\" long", "8 ft"]
    And the column "note" of "a" is ["a", "b, c", "d", "e"]

  Scenario: The rows after a quote that never closes are kept
    Given a file "a.csv" of rows 2 to 59, four of whose names have quotes
    When it is read with {"delimiter": ","}
    Then each row of "a" is kept, the quotes that close taken off
    And the issue counts of "a" are {"quotes": 2}
    And the issues of "a" are [[5, "quotes", "a quote that never closes, or closes too early, kept as text"], [42, "quotes", "a quote that never closes, or closes too early, kept as text"]]

  Scenario: No text of a row of several lines with broken quotes is lost
    Given a file "a.csv" holding 'id,name,note\n1,a,b\n2,"two\nli"ne"s",w\n3,c,d\n'
    When it is read with {"delimiter": ",", "quotechar": "\""}
    Then the rows of "a" are [{"_line": 2, "id": "1", "name": "a", "note": "b"}, {"_line": 3, "id": "2", "name": "\"two"}, {"_line": 4, "id": "li\"ne\"s\"", "name": "w"}, {"_line": 5, "id": "3", "name": "c", "note": "d"}]
    And the issue counts of "a" are {"quotes": 1, "short": 2}

  Scenario Outline: A file as it is said to be
    Given a file "t.csv" made of <text>
    When it is read with <options>
    Then the rows of "t" are <rows>

    Examples:
      | text                         | options                                                     | rows                                                                                                   |
      | "a\|b\\n1\|x;y\\n2\|z;w\\n"   | {}                                                          | [{"_line": 2, "a": "1", "b": "x;y"}, {"_line": 3, "a": "2", "b": "z;w"}]                               |
      | "a\tb\\n1\t2\\n"              | {"delimiter": "\t"}                                         | [{"_line": 2, "a": "1", "b": "2"}]                                                                     |
      | 'a,b\\n "jo" ,"x\\n'          | {"delimiter": ",", "quotechar": "none"}                     | [{"_line": 2, "a": "\"jo\"", "b": "\"x"}]                                                              |
      | "a,b\\n 1 ,2\\n"              | {"delimiter": ",", "trim": false}                           | [{"_line": 2, "a": " 1 ", "b": "2"}]                                                                   |
      | "a;b\\nx\\\\;y;2\\nz;3\\nq;4\\n" | {"escapechar": "\\\\"}                                    | [{"_line": 2, "a": "x;y", "b": "2"}, {"_line": 3, "a": "z", "b": "3"}, {"_line": 4, "a": "q", "b": "4"}] |
      | "a,b\\n'1,2',3\\n"            | {"quotechar": "'"}                                          | [{"_line": 2, "a": "1,2", "b": "3"}]                                                                   |
      | "a,b\\nx\\\\\\ny,2\\n"          | {"delimiter": ",", "quotechar": "none", "escapechar": "\\\\"} | [{"_line": 2, "a": "x\\ny", "b": "2"}]                                                                 |
      | "a b\\n1 2\\n"                | {"delimiter": "space"}                                      | [{"_line": 2, "a": "1", "b": "2"}]                                                                     |
      | "a\tb\\n1\t2\\n"              | {"delimiter": " Tab "}                                      | [{"_line": 2, "a": "1", "b": "2"}]                                                                     |
      | "a\tb\\n1\t2\\n"              | {"delimiter": "\\\\t"}                                      | [{"_line": 2, "a": "1", "b": "2"}]                                                                     |
      | "a;b\\nx\\\\;y;2\\n"           | {"delimiter": "semicolon", "escapechar": "backslash"}       | [{"_line": 2, "a": "x;y", "b": "2"}]                                                                   |
      | "a,b\\n1,x\\\\"               | {"delimiter": ",", "escapechar": "\\\\"}                    | [{"_line": 2, "a": "1", "b": "x\\\\"}]                                                                 |
      | "a\"b\\n'x\"y\\n"              | {"delimiter": "\"", "quotechar": "'"}                       | [{"_line": 2, "a": "'x", "b": "y"}]                                                                    |
      | "a\"b\\nx\\\\\"y\"2\\n"         | {"delimiter": "\"", "quotechar": "none", "escapechar": "\\\\"} | [{"_line": 2, "a": "x\"y", "b": "2"}]                                                                 |

  Scenario: A file of one escape character, whose header is to be found, is one value
    Given a file "t.csv" holding "\\"
    When it is read with {"escapechar": "backslash", "has_header": null}
    Then found "has_header" is false
    And the rows of "t" are [{"_line": 1, "column_1": "\\"}]

  Scenario Outline: A separator that is also the quote or the escape is refused
    Given a file "t.csv" holding "a,b\n1,2\n"
    When it is read with <options>
    Then reading is refused with "the separator can't also be the quote or the escape character"

    Examples:
      | options                                    |
      | {"delimiter": ",", "quotechar": ","}       |
      | {"delimiter": "\|", "escapechar": "pipe"}  |
      | {"quotechar": ","}                         |

  Scenario Outline: An option that is no character is a TypeError
    Given a file "t.csv" holding "a,b\n1,2\n"
    Then reading it with <options> is a TypeError

    Examples:
      | options                       |
      | {"delimiter": ",,"}           |
      | {"delimiter": ""}             |
      | {"quotechar": "nothing"}      |
      | {"escapechar": 1}             |
      | {"pad_by": "size"}            |
      | {"delimiter": "\\n"}            |
      | {"escapechar": "\\r"}           |
      | {"quotechar": "\\u0000"}        |
      | {"color": "red"}              |
      | {"trim": "no"}                |
      | {"has_header": "yes"}         |
      | {"has_header": 1}             |

  Scenario: The values of a short row go to the columns they look like
    Given a file "users.csv" made of "login;mail;phone\n" + rows("user{n};u{n}@example.org;+1 202 555 01{n}\n", 10, 19) + "ann@example.com\nbob\n"
    When it is read
    Then the rows of "users" end with [{"_line": 12, "mail": "ann@example.com"}, {"_line": 13, "login": "bob"}]
    And the issues of "users" are [[12, "short", "2 missing values left empty, the others put in the columns they look like"], [13, "short", "2 missing values left empty"]]

  Scenario: The values of a short row go to the first columns when it is said so
    Given a file "users.csv" made of "login;mail;phone\n" + rows("user{n};u{n}@example.org;+1 202 555 01{n}\n", 10, 19) + "ann@example.com\nbob\n"
    When it is read with {"pad_by": "position"}
    Then the rows of "users" end with [{"_line": 12, "login": "ann@example.com"}, {"_line": 13, "login": "bob"}]

  Scenario: The values of a short row of a table of very many columns go to the first ones
    Trying each column for each value would take long, and much memory.
    Given a file "t.csv" made of rows("c{n},", 1, 1999) + "c2000\n" + (rows("{n},", 1, 1999) + "2000\n") * 6 + rows("a@b.co,", 1, 999) + "a@b.co\n"
    When it is read in less than 32 MB
    Then the issues of "t" are [[8, "short", "1000 missing values left empty"]]

  Scenario: A long value that is no email is told so at once
    Given a file "t.csv" made of "id,payload\n1,ann@example.com" + ".x" * 40000 + " end\n2,ann@example.com" + ".5" * 40000 + "@b.org\n"
    When it is read in less than 2 seconds
    Then its rows are on lines [2, 3]

  Scenario: What was found is given, so a form can show it
    Given a file "t.csv" holding "a;b\n1;2\n"
    When it is read
    Then found "encoding" is "utf-8"
    And found "delimiter" is ";"
    And found "quotechar" is "\""
    And found "escapechar" is null
    And found "has_header" is true
    And reading it again with the options found gives the same rows

  Scenario: A file of one column read again with the options found
    Given a file "t.csv" holding "password\nhunter2\nletmein\n"
    When it is read
    Then found "delimiter" is null
    And found "quotechar" is "\""
    And reading it again with the options found gives the same rows

  Scenario: Quotes that are text are found as none
    Given a file "t.csv" holding "a,b\n1,2\n"
    When it is read with {"quotechar": "None"}
    Then found "quotechar" is "none"
    And reading it again with the options found gives the same rows
