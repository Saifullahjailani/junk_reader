Feature: What is broken in an XML file is read on after, and noted
  lxml reads on after most errors, and a stray end tag that ends the root begins a new
  document with the root put back. A "&" alone, HTML entities and control characters
  are repaired before. No entity is expanded, and nothing outside the file is read.

  Scenario: Ands and control characters are repaired, CDATA is kept as it is
    Given a file "a.xml" holding "<r>\n<u>Tom & J&nbsp;x &amp; y</u>\n<u>\x01z</u>\n<u><![CDATA[a & <b>]]></u>\n<u>&own;</u>\n</r>"
    When it is read
    Then the column "value" of "u" is ["Tom & J\u00a0x & y", "z", "a & <b>", "&own;"]
    And the issues of "u" in full are [[2, "broken", "2 \"&\" that are no XML read as they are meant", "<u>Tom & J&nbsp;x &amp; y</u>\n", []], [3, "broken", "1 control characters removed", "<u>\u0001z</u>\n", []], [5, "broken", "1 entities not defined kept as they are written", "<u>&own;</u>\n", []]]

  Scenario: Entities that XML has are read
    Given a file "a.xml" holding "<r><u>&amp;&lt;&#65;&#x42;</u><u>&quot;&apos;&gt;</u></r>"
    When it is read
    Then the column "value" of "u" is ["&<AB", "\"'>"]
    And there are no issues

  Scenario: CDATA over several lines is kept as it is
    Given a file "a.xml" holding "<r><u><![CDATA[a\nx\n& y]]>b</u><u>&</u></r>"
    When it is read
    Then the column "value" of "u" is ["a\nx\n& yb", "&"]
    And the issue lines of "u" are [3]

  Scenario: Control characters and NUL are removed, and noted, and DEL is kept
    Given a file "a.xml" holding "<r><u>a\x0b\x7fb</u><u>c\x00d</u></r>"
    When it is read
    Then the column "value" of "u" is ["a\u007fb", "cd"]
    And the issues of "u" are [[1, "unreadable", "NUL characters removed"], [1, "broken", "1 control characters removed"]]

  Scenario: A stray end tag in a record does not end the file
    Given a file "a.xml" holding "<r>\n<u><n>1</b></n></u>\n<u><n>2</n></u>\n<u><n>3</n></u>\n</r>\n"
    When it is read
    Then the rows of "u" are [{"_line": 2, "n": "1"}, {"_line": 3, "n": "2"}, {"_line": 4, "n": "3"}]
    And an issue of "u" is [2, "broken", "read on: Opening and ending tag mismatch: n line 2 and b"]

  Scenario: Records after a stray end tag in their holder stay in its table
    Given a file "a.xml" holding "<r><a>1</a><us>\n<u><n>1</n></u>\n<u><n>2</b></n></u></us>\n<u><n>3</n></u>\n</us></r>\n"
    When it is read
    Then the column "n" of "us.u" is ["1", "2", "3"]

  Scenario: A file that is cut off keeps its last record
    Given a file "a.xml" holding "<r>\n<u><n>1</n></u>\n<u><n>2</n></u>\n<u><n>3"
    When it is read
    Then the column "n" of "u" is ["1", "2", "3"]
    And the issues of "u" in full are [[4, "broken", "the file ends too early", "", []]]

  Scenario: A file cut inside a tag drops the last record as blank
    Given a file "a.xml" holding "<r>\n<u><n>1</n></u>\n<u><n"
    When it is read
    Then the column "n" of "u" is ["1"]
    And the issues of "u" in full are [[3, "broken", "the file ends too early", "", []], [3, "blank", "dropped", "<u><n/></u>", null]]

  Scenario Outline: What is no XML is refused: <what>
    Given a file "a.xml" holding <text>
    When it is read
    Then reading is refused with "there are no rows in it"

    Examples:
      | what          | text      |
      | text          | "hello"   |
      | nothing       | ""        |
      | an empty root | "<r/>\\n" |

  Scenario: Entities are never expanded, and no file is read
    Given a file "a.xml" with entities of its own and of the file "secret"
    When it is read
    Then the column "value" of "u" is ["&a;", "&f;"]

  Scenario: An entity of the file's own is kept as it is written, also in an attribute
    Given a file "a.xml" holding '<!DOCTYPE r [<!ENTITY a "aaaa">]>\n<r><u k="&a;">&a;</u><u k="b"/></r>'
    When it is read
    Then the rows of "u" are [{"_line": 2, "k": "&a;", "text": "&a;"}, {"_line": 2, "k": "b"}]
    And there are no issues

  Scenario Outline: Entities that grow are kept as they are written, of doctype <doctype>
    Given a file "a.xml" whose entities grow in an attribute, of doctype <doctype>
    When it is read
    Then the column "k" of "u" is ["&e9;", "1"]

    Examples:
      | doctype         |
      | r               |
      | r SYSTEM 'a> <r' |

  Scenario: A text of more than 10 MB is kept whole
    Given a file "a.xml" with a text of 11 MiB
    When it is read
    Then the column "id" of "u" is ["1", "2"]
    And the value "p" of the first row of "u" is 11 MiB of "A"
    And there are no issues

  Scenario: Line endings of CR and LF
    Given a file "a.xml" holding "<r>\r\n<u>1</u>\r\n<u>2\r\nx</u>\r\n</r>\r\n"
    When it is read
    Then the rows of "u" are [{"_line": 2, "value": "1"}, {"_line": 3, "value": "2\nx"}]

  Scenario: Blank lines before the root keep the lines right
    Given a file "a.xml" holding "\n\n<r><u>1</u>\n<u>2</u></r>"
    When it is read
    Then the rows of "u" are [{"_line": 3, "value": "1"}, {"_line": 4, "value": "2"}]

  Scenario: A second root of the same name, on a line of its own, is read on
    Given a file "a.xml" holding "<r><u>1</u><u>2</u></r>\n\n<r><u>3</u></r>\n"
    When it is read
    Then the rows of "u" are [{"_line": 1, "value": "1"}, {"_line": 1, "value": "2"}, {"_line": 3, "value": "3"}]
    And there are no issues

  Scenario: Text after the root is kept in the rest
    Given a file "a.xml" holding "<r><u>1</u><u>2</u></r>\nafter\n"
    When it is read
    Then the column "text" of "a" is ["after"]
    And the issues of "u" are [[2, "broken", "the file ends too early"]]

  Scenario: Comments and processing instructions are left out, the text around kept
    Given a file "a.xml" holding "<r><u>a<!-- c -->b<?pi x?>c</u><u>d</u></r>\n"
    When it is read
    Then the column "value" of "u" is ["abc", "d"]

  Scenario: A "<" that begins no tag is text, and the records after it are kept
    Given a file "a.xml" holding "<r>\n<u><n>a < b</n></u>\n<u><n>a <= b</n></u>\n<u><n>if (a<b)</n></u>\n<u><n>x <3</n></u>\n<u><n>5</n><!-- a < b --></u>\n</r>\n"
    When it is read
    Then the column "n" of "u" is ["a < b", "a <= b", "if (a<b)", "x <3", "5"]
    And the issues of "u" are [[2, "broken", "1 \"<\" that begin no tag read as text"], [3, "broken", "1 \"<\" that begin no tag read as text"], [4, "broken", "1 \"<\" that begin no tag read as text"], [5, "broken", "1 \"<\" that begin no tag read as text"]]

  Scenario: A reference to a surrogate is kept as it is written
    Given a file "a.xml" holding "<r><u>a&#xD800;b</u><u k=\"&#55296;\">c</u><u>d&#xDFFF;</u></r>"
    When it is read
    Then the rows of "u" are [{"_line": 1, "value": "a&#xD800;b"}, {"_line": 1, "k": "&#55296;", "text": "c"}, {"_line": 1, "value": "d&#xDFFF;"}]
    And the issues of "u" are [[1, "broken", "3 references to no character kept as they are written"]]

  Scenario: A comment is no CDATA, whatever it says, and CDATA no comment
    Given a file "a.xml" holding "<r>\n<!-- wrap text in <![CDATA[ when needed -->\n<u>Tom &amp; Jerry&nbsp;1 & co</u>\n<u><![CDATA[<!-- x]]></u>\n<u>a & b</u>\n</r>\n"
    When it is read
    Then the column "value" of "u" is ["Tom & Jerry\u00a01 & co", "<!-- x", "a & b"]
    And the issues of "u" are [[3, "broken", "2 \"&\" that are no XML read as they are meant"], [5, "broken", "1 \"&\" that are no XML read as they are meant"]]

  Scenario: An entity that isn't defined is kept as it is written, also in an attribute
    Given a file "a.xml" holding "<r><u a=\"&zz;\">1</u><u a=\"b\">&foo;AB&amp;C</u></r>\n"
    When it is read
    Then the rows of "u" are [{"_line": 1, "a": "&zz;", "text": "1"}, {"_line": 1, "a": "b", "text": "&foo;AB&C"}]
    And the issues of "u" are [[1, "broken", "2 entities not defined kept as they are written"]]

  Scenario: An entity of another file is kept as it is written, also in an attribute
    Given a file "a.xml" holding '<!DOCTYPE r [<!ENTITY a "x"><!ENTITY f SYSTEM "f.txt">]>\n<r><u k="&a;&f;">&f;</u><u k="b">c</u></r>'
    When it is read
    Then the rows of "u" are [{"_line": 2, "k": "&a;&f;", "text": "&f;"}, {"_line": 2, "k": "b", "text": "c"}]

  Scenario: An attribute given twice keeps both values
    Given a file "a.xml" holding "<r><u a=\"1\" a=\"2\">x</u><u>y</u></r>\n"
    When it is read
    Then the column "a" of "u" is ["[\"1\", \"2\"]", null]
    And the issues of "u" are [[1, "broken", "read on: Attribute a redefined"]]
