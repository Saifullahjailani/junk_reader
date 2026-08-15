Feature: The dump of each server is read, never run
  MySQL, Postgres, SQLite and SQL Server each write their dumps their own way. Each
  CREATE TABLE gives its table's columns, and each INSERT or COPY row is one row.

  Scenario: A MySQL dump
    Given a file "shop.sql" with:
      """
      -- MySQL dump 10.13
      /*!40101 SET NAMES utf8mb4 */;
      DROP TABLE IF EXISTS `users`;
      CREATE TABLE `users` (
        `id` int(11) NOT NULL AUTO_INCREMENT,
        `name` varchar(255) COLLATE utf8mb4_bin DEFAULT 'x, y',
        `balance` decimal(10,2) DEFAULT NULL,
        `is_admin` tinyint(1) NOT NULL DEFAULT '0',
        `created` datetime DEFAULT NULL,
        `photo` blob,
        PRIMARY KEY (`id`),
        KEY `name` (`name`)
      ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
      LOCK TABLES `users` WRITE;
      INSERT INTO `users` VALUES (1,'O\'Brien; (x)',1.10,1,'2026-01-01 10:00:00',NULL),
      (2,' Zoë ',NULL,0,NULL,_binary 'ab'),(3,'a\nb',-5,0,NULL,0xFF);
      INSERT INTO `users` (`name`,`id`) VALUES ('Bob',4);
      UNLOCK TABLES;
      CREATE TABLE `empty` (`id` int);
      """
    When it is read
    Then the rows of "users" are [{"_line": 15, "id": "1", "name": "O'Brien; (x)", "balance": "1.10", "is_admin": "1", "created": "2026-01-01 10:00:00"}, {"_line": 15, "id": "2", "name": "Zoë", "is_admin": "0", "photo": "ab"}, {"_line": 15, "id": "3", "name": "a\nb", "balance": "-5", "is_admin": "0", "photo": "0xFF"}, {"_line": 17, "id": "4", "name": "Bob"}]
    And the columns of "users" are:
      | name     | type     | remote type   | nullable | primary key |
      | id       | integer  | int(11)       | False    | True        |
      | name     | text     | varchar(255)  | True     | False       |
      | balance  | decimal  | decimal(10,2) | True     | False       |
      | is_admin | boolean  | tinyint(1)    | False    | False       |
      | created  | datetime | datetime      | True     | False       |
      | photo    | binary   | blob          | True     | False       |
    And the issue counts of "users" are {}
    And the tables are ["users", "empty"]
    And the table "empty" keeps 0 rows
    And found "dialect" is "mysql"

  Scenario: A Postgres dump, with COPY rows
    Given a file "app.sql" with "⇥" as a tab:
      """
      --
      -- PostgreSQL database dump
      --
      \restrict x
      SET client_encoding = 'UTF8';
      SET standard_conforming_strings = on;
      CREATE TABLE public.users (
          id bigint NOT NULL,
          tags text[],
          data jsonb DEFAULT '{}'::jsonb,
          seen timestamp with time zone
      );
      COPY public.users (id, tags, data, seen) FROM stdin;
      1⇥{a,b}⇥{"k": "a\\nb"}⇥2026-01-01 00:00:00+00
      2⇥\N⇥\N⇥\N
      3⇥x\ty
      \.
      INSERT INTO public.users VALUES (4, NULL, '{"p": "C:\dir\"}'::jsonb, now());
      CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$ LANGUAGE sql;
      ALTER TABLE ONLY public.users ADD CONSTRAINT users_pkey PRIMARY KEY (id);
      """
    When it is read
    Then the rows of "public.users" are [{"_line": 14, "id": "1", "tags": "{a,b}", "data": "{\"k\": \"a\\nb\"}", "seen": "2026-01-01 00:00:00+00"}, {"_line": 15, "id": "2"}, {"_line": 16, "id": "3", "tags": "x\ty"}, {"_line": 18, "id": "4", "data": "{\"p\": \"C:\\dir\\\"}", "seen": "now()"}]
    And the columns of "public.users" are:
      | name | type     | remote type              | nullable | primary key |
      | id   | integer  | bigint                   | False    | False       |
      | tags | list     | text[]                   | True     | False       |
      | data | object   | jsonb                    | True     | False       |
      | seen | datetime | timestamp with time zone | True     | False       |
    And the issue counts of "public.users" are {"short": 1}
    And found "dialect" is "postgres"

  Scenario: A SQLite dump has no escapes, and line breaks made by functions
    Given a file "files.sql" with:
      """
      PRAGMA foreign_keys=OFF;
      BEGIN TRANSACTION;
      CREATE TABLE files(id INTEGER PRIMARY KEY, path TEXT, note TEXT);
      INSERT INTO files VALUES(1,'C:\new\','it''s; here');
      INSERT INTO files VALUES(2,'\\srv\t',replace(replace('a\r\nb ''c''','\r',char(13)),'\n',char(10)));
      INSERT INTO files VALUES(3,NULL,unistr('a\u000ab\\c'));
      DELETE FROM sqlite_sequence;
      COMMIT;
      """
    When it is read
    Then the rows of "files" are [{"_line": 4, "id": "1", "path": "C:\\new\\", "note": "it's; here"}, {"_line": 5, "id": "2", "path": "\\\\srv\\t", "note": "a\r\nb 'c'"}, {"_line": 6, "id": "3", "note": "a\nb\\c"}]
    And the columns of "files" are:
      | name | type    | remote type | nullable | primary key |
      | id   | integer | INTEGER     | False    | True        |
      | path | text    | TEXT        | True     | False       |
      | note | text    | TEXT        | True     | False       |
    And there are no issues
    And found "dialect" is "sqlite"

  Scenario: A SQL Server script, in batches that end at GO and statements without ;
    Given a file "shop.sql" with:
      """
      USE [shop]
      GO
      /****** Object:  Table [dbo].[Users]    Script Date: 01/02/2020 10:00:00 ******/
      SET ANSI_NULLS ON
      GO
      CREATE TABLE [dbo].[Users](
        [Id] [int] IDENTITY(1,1) NOT NULL,
        [Name] [nvarchar](50) NULL,
        [Folder] [nvarchar](max) NULL,
       CONSTRAINT [PK_Users] PRIMARY KEY CLUSTERED
      (
        [Id] ASC
      )WITH (PAD_INDEX = OFF) ON [PRIMARY]
      ) ON [PRIMARY]
      GO
      CREATE PROCEDURE [dbo].[AddUser] @name nvarchar(50)
      AS
      BEGIN
        SET NOCOUNT ON
        INSERT INTO [dbo].[Users] ([Name]) VALUES (@name);
      END
      GO
      SET IDENTITY_INSERT [dbo].[Users] ON

      INSERT [dbo].[Users] ([Id], [Name], [Folder]) VALUES (1, N'Ann', N'C:\ann\')
      INSERT [dbo].[Users] ([Id], [Name], [Folder]) VALUES (2, N'a
      GO
      SET b; c', NULL)
      GO
      INSERT [dbo].[Users] ([Id], [Name], [Folder])
      VALUES (3, N'Иван', N'x'),
             (4, N'O''Brien', N'y')
      SET IDENTITY_INSERT [dbo].[Users] OFF
      GO
      """
    When it is read
    Then the rows of "shop.dbo.Users" are [{"_line": 25, "id": "1", "name": "Ann", "folder": "C:\\ann\\"}, {"_line": 26, "id": "2", "name": "a\nGO\nSET b; c"}, {"_line": 30, "id": "3", "name": "Иван", "folder": "x"}, {"_line": 30, "id": "4", "name": "O'Brien", "folder": "y"}]
    And the columns of "shop.dbo.Users" are:
      | name   | type    | remote type   | nullable | primary key |
      | id     | integer | int           | False    | True        |
      | name   | text    | nvarchar(50)  | True     | False       |
      | folder | text    | nvarchar(max) | True     | False       |
    And found "dialect" is "mssql"

  Scenario: Rows come as their lines are read, also without ;
    Given 999 lines of "INSERT [dbo].[t] ([id]) VALUES ({n})" without ;
    When they are parsed
    Then row n comes with at most n + 1 lines read

  Scenario: A table of one name in two databases is two tables
    Given a file "two.sql" with:
      """
      -- MySQL dump
      USE `a`;
      CREATE TABLE `users` (`id` int);
      INSERT INTO `users` VALUES (1);
      USE `b`;
      CREATE TABLE `users` (`name` text);
      INSERT INTO `users` VALUES ('x');
      INSERT INTO `a`.`users` VALUES (2);
      """
    When it is read
    Then the tables are ["a.users", "b.users"]
    And the rows of "a.users" are [{"_line": 4, "id": "1"}, {"_line": 8, "id": "2"}]
    And the rows of "b.users" are [{"_line": 7, "name": "x"}]

  Scenario: Columns named in another case and order are those of the CREATE TABLE
    Given a file "t.sql" with:
      """
      CREATE TABLE t (id int, userName text);
      INSERT INTO t (USERNAME, ID) VALUES ('x', 1);
      """
    When it is read
    Then the rows of "t" are [{"_line": 2, "id": "1", "user_name": "x"}]

  Scenario: Rows of fewer or more values than columns are kept
    Given a file "t.sql" with:
      """
      INSERT INTO t (a, b) VALUES (1), (1, 2), (1, 2, 3, NULL);
      """
    When it is read
    Then the rows of "t" are [{"_line": 1, "a": "1"}, {"_line": 1, "a": "1", "b": "2"}, {"_line": 1, "a": "1", "b": "2"}]
    And the extras of "t" are [null, null, ["3", ""]]
    And the issue counts of "t" are {"short": 1, "long": 1}

  Scenario: Columns nothing names are numbered
    Given a file "t.sql" holding "INSERT INTO t VALUES (1,'x');"
    When it is read
    Then the rows of "t" are [{"_line": 1, "column_1": "1", "column_2": "x"}]
    And found "dialect" is "unknown"

  Scenario: Broken rows are dropped and what changes rows is skipped, each an issue
    Given a file "t.sql" with:
      """
      -- MySQL dump
      INSERT INTO `t` (`a`,`b`) VALUES (1,'x'),(2,'O'Brien'),(3,'y');
      UPDATE `t` SET `a` = 5;
      INSERT INTO `t` (`a`,`b`) VALUES (4,'never closed);
      INSERT INTO `t` (`a`,`b`) VALUES (5,'z');
      """
    When it is read
    Then the rows of "t" are [{"_line": 2, "a": "1", "b": "x"}, {"_line": 2, "a": "2", "b": "O'Brien"}, {"_line": 2, "a": "3", "b": "y"}, {"_line": 5, "a": "5", "b": "z"}]
    And the "quotes" issue of "t" was "O'Brien" and is kept
    And the "skipped" issue of "t" was "UPDATE `t` SET `a` = 5" and is dropped
    And the "broken" issue of "t" holds "never closed" and is dropped

  Scenario: An empty dump is refused
    Given a file "t.sql" holding ""
    When it is read
    Then reading is refused with "there are no rows in it"

  Scenario: A dump with a CREATE TABLE alone has its table
    Given a file "t.sql" holding "CREATE TABLE t (id int);\n"
    When it is read
    Then the tables are ["t"]
    And the table "t" keeps 0 rows

  Scenario: A dump is known by its text, without its ending
    Given a file "export" holding "-- MySQL dump\nINSERT INTO `t` VALUES (1);\n"
    When it is read
    Then the rows of "t" are [{"_line": 2, "column_1": "1"}]
    And found "dialect" is "mysql"
