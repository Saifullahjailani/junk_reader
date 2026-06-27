Feature: An element that is there more than once is a record, and all the rest one row
  Each kind of record is a table, called by its path without the root. All that is in
  no record is one row of the table called as the file.

  Scenario Outline: Records and the rest, read in parts of <chars> characters
    Given lines come in parts of at most <chars> characters
    And a file "file.xml" with:
      """
      <?xml version="1.0"?>
      <export count="2" xmlns:x="urn:x">
      <info><date>2026</date></info>
      <users>
      <user id="1"><name> Zoë </name><phone>1</phone><phone>2</phone></user>
      <x:user id="2"><name>Bob</name><home><city>Rome</city></home>hi</x:user>
      </users>
      <order>7</order><order>8</order>
      </export>
      """
    When it is read
    Then the rows of "users.user" are [{"_line": 5, "id": "1", "name": "Zoë", "phone": "[\"1\", \"2\"]"}, {"_line": 6, "id": "2", "name": "Bob", "home_city": "Rome", "text": "hi"}]
    And the rows of "order" are [{"_line": 8, "value": "7"}, {"_line": 8, "value": "8"}]
    And the rows of "file" are [{"_line": 1, "info_date": "2026", "count": "2"}]
    And the tables are ["users.user", "order", "file"]
    And there are no issues

    Examples:
      | chars   |
      | 1048576 |
      | 5       |

  Scenario: When nothing is there twice, all is one row
    Given a file "file.xml" holding "<user><name>Ada</name></user>"
    When it is read
    Then the tables are ["file"]
    And the rows of "file" are [{"_line": 1, "name": "Ada"}]

  Scenario: Many records, each on its line
    Given lines come in parts of at most 100000 characters
    And a file "a.xml" of 70000 records, one a line
    When it is read
    Then the column "n" of "u" counts from 0 to 69999, the last on line 70001

  Scenario: Records that begin 8 MB into the file are records still
    Given a file "a.xml" whose records begin 8 MB in
    When it is read
    Then "users.user" kept 8100 rows
    And the column "id" of "orders.order" is ["1", "2"]

  Scenario: Text between the records and other elements stays
    Given a file "a.xml" holding "<users>t1<user><id>1</id></user>\n t2 <user><id>2</id></user><!-- c -->\nt3\n<meta>m</meta>\nt4\n</users>"
    When it is read
    Then all that is kept holds ["t1", "t2", "t3", "t4"]
    And the rows of "user" are [{"_line": 1, "id": "1"}, {"_line": 2, "id": "2"}]
    And the rows of "a" are [{"_line": 1, "text": "[\"t1\", \"t2\", \"t3\", \"t4\"]", "meta": "m"}]

  Scenario: Text around records in the root stays
    Given a file "a.xml" holding "<doc>Intro <b>x</b> more <b>y</b> end</doc>"
    When it is read
    Then all that is kept holds ["Intro", "x", "more", "y", "end"]
    And the column "value" of "b" is ["x", "y"]
    And the rows of "a" are [{"_line": 1, "text": "[\"Intro\", \"more\", \"end\"]"}]

  Scenario: Text of a holder is kept under its path
    Given a file "a.xml" holding "<r><users>t1<u>1</u><u>2</u></users></r>"
    When it is read
    Then the rows of "a" are [{"_line": 1, "users_text": "t1"}]

  Scenario: Attributes of one name in two namespaces are both kept
    Given a file "file.xml" holding '<r a="1" x:a="2" xmlns:x="urn:x"><u>1</u><u>2</u></r>'
    When it is read
    Then the rows of "file" are [{"_line": 1, "a": "[\"1\", \"2\"]"}]

  Scenario: A record element of another namespace goes to the same table
    Given a file "a.xml" holding '<r xmlns:x="urn:x"><u>1</u><x:u>2</x:u></r>'
    When it is read
    Then the tables are ["u"]
    And the column "value" of "u" is ["1", "2"]

  Scenario: Texts, attributes and children of a record
    Given a file "a.xml" holding '<r xmlns:n="urn:n"><u n:id="1" id="2"><a>foo<!-- c -->bar</a><b>x <i>y</i> z</b><c>fish &chips; more</c></u></r>'
    When it is read with {"record_tag": "u"}
    Then the rows of "u" are [{"_line": 1, "id": "[\"1\", \"2\"]", "a": "foobar", "b_i": "y", "b_text": "x  z", "c": "fish &chips; more"}]

  Scenario: An attribute and a child of one name are two columns
    Given a file "a.xml" holding '<r><u id="1"><id>2</id></u><u id="3"><id>4</id></u></r>'
    When it is read
    Then the rows of "u" are [{"_line": 1, "id": "1", "id_2": "2"}, {"_line": 1, "id": "3", "id_2": "4"}]
    And the issues of "u" are [[1, "header", "one more column id, now id_2"]]

  Scenario: A parent that is there more than once is the record, its children a list
    Given a file "a.xml" holding "<r><g><u>1</u><u>2</u></g><g><u>3</u></g></r>"
    When it is read
    Then the tables are ["g"]
    And the column "u" of "g" is ["[\"1\", \"2\"]", "3"]

  Scenario: A table of records named as the file makes the rest a table of its own
    Given a file "u.xml" holding '<r a="1"><u>1</u><u>2</u></r>'
    When it is read
    Then the tables are ["u", "u_document"]
    And the rows of "u_document" are [{"_line": 1, "a": "1"}]

  Scenario: Elements nested deeper than 20 levels stay XML text
    Given a file "a.xml" with elements 1500 deep in a record
    When it is read with {"record_tag": "u"}
    Then "u" kept 1 rows
    And the column "id" of "u" is ["1"]
    And a value of the rows of "u" holds "<d>t</d>"

  Scenario: Records of one name in two holders are two tables, in every process
    Given a file "a.xml" holding "<root><a><t>1</t><t>2</t></a><b><t>3</t><t>4</t></b></root>\n"
    When it is read
    Then the tables are ["a.t", "b.t"]
    And the column "value" of "a.t" is ["1", "2"]
    And the column "value" of "b.t" is ["3", "4"]

  Scenario: A record in another of its name stays in it
    Given a file "a.xml" holding "<all><post><text>first</text><post><text>reply</text></post> end</post><post><text>second</text></post></all>"
    When it is read with {"record_tag": "post"}
    Then the rows of "post" are [{"_line": 1, "text": "first", "post_text": "reply", "text_2": "end"}, {"_line": 1, "text": "second"}]

  Scenario Outline: Records are the elements of the tag chosen: <tag>
    Given a file "a.xml" holding '<shop><group name="a"><user>1</user><user>2</user></group><group name="b"><user>3</user></group><one>x</one></shop>'
    When it is read with <options>
    Then the tables are <tables>

    Examples:
      | tag  | options                 | tables              |
      | none | {}                      | ["group", "a"]      |
      | user | {"record_tag": "user"}  | ["group.user", "a"] |
      | shop | {"record_tag": "shop"}  | ["group", "a"]      |

  Scenario: The elements that hold the chosen records give their values to the rest
    Given a file "a.xml" holding '<shop><group name="a"><user>1</user><user>2</user></group><group name="b"><user>3</user></group><one>x</one></shop>'
    When it is read with {"record_tag": "user"}
    Then the column "value" of "group.user" is ["1", "2", "3"]
    And the rows of "a" are [{"_line": 1, "one": "x", "group_name": "[\"a\", \"b\"]"}]

  Scenario: A tag chosen that is in no record makes a table of its own
    Given a file "a.xml" holding "<r><info><x>1</x></info><u>1</u><u>2</u></r>"
    When it is read with {"record_tag": "x"}
    Then the tables are ["info.x", "u"]
    And the column "value" of "info.x" is ["1"]

  Scenario: A tag chosen that isn't there is refused
    Given a file "a.xml" holding "<shop><user>1</user></shop>"
    When it is read with {"record_tag": "person"}
    Then reading is refused with "no <person> elements found in it"

  Scenario Outline: A tag chosen that is no name is a TypeError
    Given a file "a.xml" holding "<r><u>1</u></r>"
    Then reading it with <options> is a TypeError

    Examples:
      | options               |
      | {"record_tag": ""}    |
      | {"record_tag": ["u"]} |
      | {"record_tag": 1}     |

  Scenario: The name of the rest table may be chosen
    Given a file "a.xml" holding '<r a="1"><u>1</u><u>2</u></r>'
    When it is read with {"table": "people"}
    Then the tables are ["u", "people"]

  Scenario: An empty record is dropped as blank
    Given a file "a.xml" holding "<r>\n<u/>\n<u a=\"1\"/>\n<u> </u>\n</r>\n"
    When it is read
    Then the rows of "u" are [{"_line": 3, "a": "1"}]
    And the issues of "u" in full are [[2, "blank", "dropped", "<u/>", null], [4, "blank", "dropped", "<u> </u>", null]]

  Scenario: The attributes of a root alone are a row
    Given a file "a.xml" holding "<r a='1'/>\n"
    When it is read
    Then the rows of "a" are [{"_line": 1, "a": "1"}]
    And there are no issues
