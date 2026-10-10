Feature: An XML file made to be hard to read costs time and memory as its size does
  Nothing outside the file is read, whatever it asks for. Names, attributes and
  declarations made to be slow to read are read in time that grows with the file.

  Scenario: A "<" before a long name that is no tag is read quickly
    Given a file "a.xml" made of '<r><u>' + '<' + 'é' * 28 + '!</u><u>2</u></r>'
    When it is read in less than 3 seconds
    Then the column "value" of "u" is ["<éééééééééééééééééééééééééééé!", "2"]

  Scenario: An element with many attributes is read quickly
    Given a file "a.xml" made of '<r><u ' + ' '.join(f'a{n}="{n}"' for n in range(100000)) + '/><u a0="x"/></r>'
    When it is read in less than 5 seconds
    Then "u" kept 2 rows
    And the column "a99" of "u" is ["99", null]

  Scenario Outline: An encoding the file can't be in is not believed: <encoding>
    Given a file "a.xml" written in cp1252 that says it is in "<encoding>": "<r><u>café</u><u>b</u></r>"
    When it is read
    Then the column "value" of "u" is ["café", "b"]

    Examples:
      | encoding       |
      | utf-16         |
      | utf-32         |
      | idna           |
      | punycode       |
      | undefined      |
      | base64         |
      | rot13          |
      | cp037          |
      | unicode_escape |
      | utf-7          |

  Scenario Outline: No file is read for an entity, by <way>
    Given a file "a.xml" that reads a file holding "TOPSECRET" by <way>
    When it is read
    Then nothing that is kept holds "TOPSECRET"
    And "u" kept 2 rows

    Examples:
      | way                |
      | an external DTD    |
      | a parameter entity |
      | an XInclude        |

  Scenario: Nothing is asked of a server for a DTD or an entity
    Given a file "a.xml" whose DTD and entities are on a server
    When it is read
    Then the server was never called
    And the rows of "u" are [{"_line": 2, "k": "&n;", "text": "&n;"}, {"_line": 2, "k": "b", "text": "c"}]

  Scenario: An element a record holds too many times is a table of its own
    Given records that hold an element at most 3 times
    And a file "a.xml" holding '<r><u id="1"><v>1</v><v>2</v><v>3</v><v>4</v></u><u id="2"><v>5</v></u></r>'
    When it is read
    Then the column "value" of "u.v" is ["1", "2", "3", "4", "5"]
    And the rows of "a" are [{"_line": 1, "u_id": "[\"1\", \"2\"]"}]

  Scenario: The rest of a long file is in rows of a few thousand values
    Given rows of the rest of the file of at most 2 values
    And a file "a.xml" holding "<r><a>1</a><b>2</b><c>3</c><u>1</u><u>2</u></r>"
    When it is read
    Then the column "value" of "u" is ["1", "2"]
    And the rows of "a" are [{"_line": 1, "a": "1", "b": "2"}, {"_line": 1, "c": "3"}]

  Scenario: A BOM of files put together is passed over
    Given a file "a.xml" holding "<r><u>1</u><u>2</u></r>\n\ufeff<r><u>3</u></r>\n"
    When it is read
    Then the rows of "u" are [{"_line": 1, "value": "1"}, {"_line": 1, "value": "2"}, {"_line": 2, "value": "3"}]
    And there are no issues

  Scenario Outline: Text too long to hold, between two tags, is refused
    Given a file "a.xml.gz" gzipped from <xml>
    When it is read in a process of its own
    Then reading is refused with "line 1 has more than 33,554,432 bytes between two tags"
    And that process took at most 250 MB

    Examples:
      | xml                                                             |
      | "<r><i><v>" + "x" * 40000000 + "</v></i><i><v>2</v></i></r>"     |
      | "<r><i><v><![CDATA[" + "x" * 40000000 + "</v></i></r>"           |

  Scenario: An entity of the file's own used in each of many records loses none of them
    Given a file "a.xml.gz" gzipped from '<!DOCTYPE r [<!ENTITY f "' + "x" * 1000 + '">]>\n<r>\n' + "<u><v>1</v><w>&f;</w></u>\n" * 20000 + "</r>\n"
    When it is read
    Then "u" kept 20000 rows
    And there are no issues

  Scenario Outline: A reference to no character where a CDATA section seems to begin is refused
    Given a file "a.xml" holding <xml>
    When it is read
    Then reading is refused with "it holds text that can't be read"

    Examples:
      | xml                                                |
      | b'<d s="<![CDATA[&#xD800;"'                        |
      | b'<r><i s="<![CDATA[&#xD800;">1</i><i>2</i></r>'   |
