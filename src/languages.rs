// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::path::Path;

pub struct Language {
    pub name: &'static str,
    pub syntax: &'static str,
    pub extensions: &'static [&'static str],
    pub files: &'static [&'static str],
    pub line_comments: &'static [&'static str],
    pub block_comment: Option<(&'static str, &'static str)>,
    pub strings: &'static str,
    pub keywords: &'static str,
    pub case_insensitive: bool,
    pub extra: &'static [(&'static str, &'static str)],
}

const fn lang(name: &'static str, syntax: &'static str, extensions: &'static [&'static str]) -> Language {
    Language {
        name,
        syntax,
        extensions,
        files: &[],
        line_comments: &[],
        block_comment: None,
        strings: "\"'",
        keywords: "",
        case_insensitive: false,
        extra: &[],
    }
}

const C_KEYWORDS: &str = "auto break case char const continue default do double else enum extern float for goto if inline int long register restrict return short signed sizeof static struct switch typedef union unsigned void volatile while _Bool _Complex bool true false NULL include define ifdef ifndef endif pragma";

pub static LANGUAGES: &[Language] = &[
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), keywords: "break case catch class const continue default delete do dynamic each else extends false final finally for function get if implements import in include instanceof interface internal is native new null override package private protected public return set static super switch this throw true try typeof use var void while with Number String Boolean Array Object int uint trace", ..lang("ActionScript", "ActionScript", &["as"]) },
    Language { line_comments: &["--"], strings: "\"", keywords: "abort abs abstract accept access aliased all and array at begin body case constant declare delay delta digits do else elsif end entry exception exit for function generic goto if in interface is limited loop mod new not null of or others out overriding package pragma private procedure protected raise range record rem renames requeue return reverse select separate some subtype synchronized tagged task terminate then type until use when while with xor Integer Natural Positive Float Boolean String Character", case_insensitive: true, ..lang("Ada", "Ada", &["ada", "adb", "ads"]) },
    Language { line_comments: &["--"], block_comment: Some(("/*", "*/")), strings: "\"", keywords: "ABSENT ABSTRACT-SYNTAX ALL APPLICATION AUTOMATIC BEGIN BIT BMPString BOOLEAN BY CHARACTER CHOICE CLASS COMPONENT COMPONENTS CONSTRAINED CONTAINING DEFAULT DEFINITIONS EMBEDDED ENCODED END ENUMERATED EXCEPT EXPLICIT EXPORTS EXTENSIBILITY EXTERNAL FALSE FROM GeneralizedTime GraphicString IA5String IDENTIFIER IMPLICIT IMPLIED IMPORTS INCLUDES INSTANCE INTEGER INTERSECTION MAX MIN MINUS-INFINITY NULL NumericString OBJECT ObjectDescriptor OCTET OF OPTIONAL PATTERN PDV PLUS-INFINITY PRESENT PrintableString PRIVATE REAL RELATIVE-OID SEQUENCE SET SIZE STRING SYNTAX T61String TAGS TeletexString TRUE TYPE-IDENTIFIER UNION UNIQUE UNIVERSAL UniversalString UTCTime UTF8String VideotexString VisibleString WITH", ..lang("ASN.1", "", &["asn", "asn1"]) },
    Language { line_comments: &["'"], keywords: "dim set if then else elseif end sub function response request server session application write redirect for each next do loop while wend select case with nothing true false and or not call option explicit", case_insensitive: true, ..lang("ASP", "HTML (ASP)", &["asp", "asa"]) },
    Language { line_comments: &[";", "#"], keywords: "mov add sub mul div inc dec push pop call ret jmp je jne jz jnz jg jl jge jle cmp test and or xor not shl shr lea nop int syscall section global extern db dw dd dq resb resw resd times equ eax ebx ecx edx esi edi esp ebp rax rbx rcx rdx rsi rdi rsp rbp r8 r9 r10 r11 r12 r13 r14 r15", case_insensitive: true, ..lang("Assembly", "x86_64 Assembly", &["asm", "s", "nasm", "yasm", "inc"]) },
    Language { line_comments: &[";"], block_comment: Some(("#cs", "#ce")), keywords: "And ByRef Case Const ContinueCase ContinueLoop Default Dim Do Else ElseIf EndFunc EndIf EndSelect EndSwitch EndWith Enum Exit ExitLoop False For Func Global If In Local Next Not Null Or ReDim Return Select Static Step Switch Then To True Until Volatile WEnd While With MsgBox Run Send Sleep WinActivate WinWait ControlClick ConsoleWrite FileOpen FileRead FileWrite FileClose StringLen StringSplit StringReplace", case_insensitive: true, extra: &[("#(include|include-once|RequireAdmin|NoTrayIcon|AutoIt3Wrapper_\\w+)\\b.*$", "keyword.other.directive"), ("\\$\\w+", "variable.other"), ("@\\w+", "constant.language")], ..lang("AutoIt", "", &["au3"]) },
    Language { line_comments: &["#"], block_comment: Some(("/*", "*/")), strings: "\"", keywords: "AviSource DirectShowSource ImageSource BlankClip ColorBars Version Trim AlignedSplice UnalignedSplice Crop AddBorders Resize BilinearResize BicubicResize LanczosResize Spline36Resize PointResize ConvertToRGB ConvertToRGB32 ConvertToYV12 ConvertToYUY2 FlipVertical FlipHorizontal TurnLeft TurnRight Levels Tweak ColorYUV AssumeFPS ChangeFPS ConvertFPS SelectEvery SelectEven SelectOdd Interleave Dissolve FadeIn FadeOut FadeIO Subtitle Info Import LoadPlugin global function return last true false Eval Apply try catch", case_insensitive: true, ..lang("AviSynth", "", &["avs", "avsi"]) },
    Language { line_comments: &["|"], block_comment: Some(("/*", "*/")), strings: "\"", keywords: "table field domain long double string mutable boolean extern function void return if then else endif while endwhile for endfor repeat until on case endcase default select from where order by group having selectdo selectempty endselect selecterror as and or not true false db.insert db.update db.delete db.first db.next db.retry.point commit.transaction abort.transaction import export step on.choice before.program after.program main.table.io field.all", case_insensitive: true, ..lang("BaanC", "", &["bc", "cln"]) },
    Language { line_comments: &["rem ", "::", "REM "], strings: "\"", keywords: "echo set if else goto call exit for in do not exist defined errorlevel equ neq lss leq gtr geq setlocal endlocal enabledelayedexpansion shift pause cls cd pushd popd mkdir rmdir del copy move start title type choice", case_insensitive: true, ..lang("Batch", "Batch File", &["bat", "cmd", "nt"]) },
    Language { line_comments: &[";"], strings: "\"", keywords: "If Then Else ElseIf EndIf End While Wend Repeat Until Forever For To Step Next Each Select Case Default Function Return Type Field New Delete First Last Before After Insert Global Local Dim Const Data Read Restore Gosub Goto Exit And Or Not Xor Mod Shl Shr Sar True False Null Pi Include Graphics Graphics3D Cls Flip Text Print Input WaitKey KeyDown KeyHit MouseX MouseY LoadImage DrawImage CreateImage LoadSound PlaySound Rand Rnd Millisecs", case_insensitive: true, ..lang("Blitz Basic", "", &["bb", "decls"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), keywords: C_KEYWORDS, ..lang("C", "C", &["c", "h"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), keywords: "abstract as async await base bool break byte case catch char checked class const continue decimal default delegate do double else enum event explicit extern false finally fixed float for foreach goto if implicit in int interface internal is lock long namespace new null object operator out override params private protected public readonly record ref return sbyte sealed short sizeof stackalloc static string struct switch this throw true try typeof uint ulong unchecked unsafe ushort using var virtual void volatile when where while yield get set init value nameof Console WriteLine List Dictionary Task", ..lang("C#", "C#", &["cs", "csx"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), keywords: "auto break case char const continue default do double else enum extern float for goto if inline int long register restrict return short signed sizeof static struct switch typedef union unsigned void volatile while bool true false include define ifdef ifndef endif pragma alignas alignof and asm catch class concept consteval constexpr constinit co_await co_return co_yield decltype delete explicit export friend mutable namespace new noexcept nullptr operator or override final private protected public requires static_assert static_cast dynamic_cast reinterpret_cast const_cast template this thread_local throw try typeid typename using virtual wchar_t std string vector map unique_ptr shared_ptr size_t", ..lang("C++", "C++", &["cpp", "cc", "cxx", "c++", "hpp", "hh", "hxx", "h++", "ino", "ipp", "tpp"]) },
    Language { block_comment: Some(("(*", "*)")), strings: "\"", keywords: "and as assert begin class constraint do done downto else end exception external false for fun function functor if in include inherit initializer lazy let match method module mutable new nonrec object of open or private rec sig struct then to true try type val virtual when while with print_endline printf List Array String", ..lang("Caml", "OCaml", &["ml", "mli", "mll", "mly"]) },
    Language { line_comments: &["#"], strings: "\"", keywords: "cmake_minimum_required project add_executable add_library target_link_libraries target_include_directories target_compile_definitions target_compile_options target_sources include_directories link_directories find_package find_library find_path set unset option if elseif else endif foreach endforeach while endwhile function endfunction macro endmacro message install add_subdirectory add_custom_command add_custom_target add_dependencies configure_file file list string math include return PUBLIC PRIVATE INTERFACE REQUIRED COMPONENTS STATIC SHARED CMAKE_CXX_STANDARD CMAKE_BUILD_TYPE", case_insensitive: true, files: &["cmakelists.txt"], ..lang("CMake", "CMake", &["cmake"]) },
    Language { line_comments: &["*>"], strings: "\"'", keywords: "ACCEPT ADD ALL ALSO AND ARE AT AUTHOR BY CALL CANCEL CLOSE COMPUTE COPY DATA DELETE DISPLAY DIVIDE DIVISION ELSE END END-IF END-PERFORM ENVIRONMENT EVALUATE EXIT FD FILE FILE-CONTROL FROM GIVING GO GOBACK IDENTIFICATION IF IN INPUT INPUT-OUTPUT INTO IS LINKAGE MOVE MULTIPLY NOT OF OPEN OR OUTPUT PERFORM PIC PICTURE PROCEDURE PROGRAM-ID READ REDEFINES REPLACE RUN SECTION SELECT SET SPACES STOP STRING SUBTRACT THEN TIMES TO UNTIL USING VALUE VARYING WHEN WORKING-STORAGE WRITE ZERO ZEROS ZEROES", case_insensitive: true, ..lang("COBOL", "COBOL", &["cob", "cbl", "cpy", "cobol"]) },
    Language { line_comments: &["#"], block_comment: Some(("###", "###")), keywords: "and break by catch class continue delete do else extends false finally for if in instanceof is isnt loop new no not null of off on or return super switch then this throw true try typeof undefined unless until when while yes yield require console log", ..lang("CoffeeScript", "CoffeeScript", &["coffee", "cson", "litcoffee"]) },
    Language { line_comments: &[";", "//"], block_comment: Some(("/*", "*/")), strings: "\"", keywords: "instr endin opcode endop sr kr ksmps nchnls nchnls_i 0dbfs if then else elseif endif while do od until goto igoto kgoto timout reinit rigoto rireturn xin xout oscil oscili poscil vco2 linseg expseg line expon madsr adsr linen moogladder butterlp butterhp reverb freeverb outs out outch in ins pan2 rand random rnd p1 p2 p3 p4 p5 CsoundSynthesizer CsOptions CsInstruments CsScore", ..lang("Csound", "", &["orc", "sco", "csd"]) },
    Language { block_comment: Some(("/*", "*/")), keywords: "align-items background background-color border border-radius bottom box-shadow color content cursor display flex flex-direction float font font-family font-size font-weight gap grid grid-template-columns height justify-content left letter-spacing line-height margin margin-top margin-bottom max-width min-height opacity outline overflow padding position right text-align text-decoration top transform transition visibility width z-index important media keyframes import none auto inherit initial block inline inline-block absolute relative fixed sticky solid center", ..lang("CSS", "CSS", &["css"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), keywords: "abstract alias align asm assert auto body bool break byte case cast catch char class const continue dchar debug default delegate deprecated do double else enum export extern false final finally float for foreach foreach_reverse function goto if immutable import in inout int interface invariant is lazy long mixin module new nothrow null out override package pragma private protected public pure real ref return scope shared short static struct super switch synchronized template this throw true try typeof ubyte uint ulong union unittest ushort version void wchar while with writeln", ..lang("D", "D", &["d", "di"]) },
    Language { strings: "", ..lang("Diff", "Diff", &["diff", "patch"]) },
    Language { line_comments: &["%"], strings: "\"", keywords: "after and andalso band begin bnot bor bsl bsr bxor case catch cond div end fun if let not of or orelse receive rem try when xor module export import define record spawn self true false ok error undefined io format lists maps", ..lang("Erlang", "Erlang", &["erl", "hrl", "escript", "app.src"]) },
    Language { line_comments: &["\\ "], block_comment: Some(("( ", ")")), strings: "\"", keywords: ": ; IF ELSE THEN DO LOOP +LOOP BEGIN UNTIL WHILE REPEAT AGAIN CASE OF ENDOF ENDCASE VARIABLE CONSTANT VALUE CREATE DOES> ALLOT CELLS CELL+ HERE , C, @ ! C@ C! +! DUP DROP SWAP OVER ROT NIP TUCK PICK ROLL >R R> R@ EMIT CR SPACE SPACES TYPE . .\" S\" ABS MIN MAX MOD /MOD AND OR XOR INVERT LSHIFT RSHIFT EXIT RECURSE IMMEDIATE LITERAL POSTPONE EXECUTE ' ['] INCLUDE", case_insensitive: true, ..lang("Forth", "", &["fth", "4th", "fs", "forth", "frt"]) },
    Language { line_comments: &["!"], strings: "\"'", keywords: "program end subroutine function module use implicit none integer real double precision complex logical character parameter dimension allocatable allocate deallocate intent in out inout if then else elseif endif do enddo while select case default call return contains print write read open close format stop continue goto type public private interface pure elemental recursive result", case_insensitive: true, ..lang("Fortran", "Fortran (Modern)", &["f90", "f95", "f03", "f08", "f", "for", "f77", "ftn"]) },
    Language { line_comments: &["'", "rem "], block_comment: Some(("/'", "'/")), strings: "\"", keywords: "Abs Alias And Any As Asc Byte ByRef ByVal Case Cast Chr Const Continue Declare DefInt Dim Do Double Else ElseIf End Enum Exit Extern False For Function Get GoSub GoTo If Implements Import Input Integer Is Let Lib Line Long LongInt Loop Mod Namespace New Next Not Nothing Operator Or Print Private Property Protected Public Ptr Randomize ReDim Return Scope Select Shared Short Single Sleep Static Step String Sub Then This To True Type UByte UInteger ULong ULongInt Union Until UShort Var Wend While With WString ZString Xor", case_insensitive: true, extra: &[("^\\s*#\\s*\\w+.*$", "keyword.other.directive")], ..lang("FreeBASIC", "", &["bas", "bi"]) },
    Language { line_comments: &["//"], strings: "'\"", keywords: "G4C Window Xbutton Xtextbox Xlistview Xcycler Xcheckbox Xradio Xicon Xmenu Xonload Xonclose Xonreturn Xtimer Xpipe Xroutine If Else Endif While EndWhile For EndFor Break Gosub Return Guiopen Guiclose Guiwindow Gosub SetVar Update Run Cli Info Set Delvar Extract Appvar Lvuse Lvadd Lvclear Lvsort Say Ask Use Attr Button Text Box Image", case_insensitive: true, ..lang("Gui4Cli", "", &["gc"]) },
    Language { line_comments: &["--"], block_comment: Some(("{-", "-}")), strings: "\"", keywords: "case class data default deriving do else foreign if import in infix infixl infixr instance let module newtype of then type where qualified as hiding forall mdo family Int Integer Double Float Char String Bool True False Maybe Just Nothing Either Left Right IO Monad Functor putStrLn print return map filter foldr foldl", ..lang("Haskell", "Haskell", &["hs", "lhs"]) },
    Language { block_comment: Some(("<!--", "-->")), keywords: "html head body title meta link script style div span p a img ul ol li table tr td th thead tbody form input button select option textarea label section article header footer nav main aside h1 h2 h3 h4 h5 h6 br hr strong em code pre iframe canvas video audio source class id href src alt type name value rel charset content width height style onclick", case_insensitive: true, ..lang("HTML", "HTML", &["html", "htm", "xhtml", "shtml"]) },
    Language { line_comments: &[";", "#"], strings: "\"", ..lang("INI", "INI", &["ini", "cfg", "conf", "inf", "properties", "desktop", "service"]) },
    Language { strings: "", ..lang("Intel HEX", "", &["hex", "ihex", "ihx"]) },
    Language { line_comments: &[";", "//"], block_comment: Some(("{", "}")), strings: "\"'", keywords: "Setup Files Dirs Icons Run UninstallRun UninstallDelete Registry Tasks Types Components Languages Messages CustomMessages Code INI InstallDelete AppName AppVersion AppPublisher AppId DefaultDirName DefaultGroupName OutputBaseFilename Compression SolidCompression Source DestDir DestName Flags Filename Parameters WorkingDir Root Subkey ValueType ValueName ValueData Check Description GroupDescription begin end procedure function var const if then else for to do while repeat until case of result and or not true false", case_insensitive: true, extra: &[("^\\s*\\[[^\\]]+\\]", "entity.name.section"), ("^\\s*#\\w+.*$", "keyword.other.directive")], ..lang("Inno Setup", "", &["iss", "isl"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), keywords: "abstract assert boolean break byte case catch char class const continue default do double else enum extends final finally float for goto if implements import instanceof int interface long native new null package private protected public record return sealed short static strictfp super switch synchronized this throw throws transient true false try var void volatile while yield String System out println List ArrayList Map HashMap Override", ..lang("Java", "Java", &["java"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), strings: "\"'`", keywords: "async await break case catch class const continue debugger default delete do else export extends false finally for from function get if import in instanceof let new null of return set static super switch this throw true try typeof undefined var void while with yield console log document window addEventListener querySelector getElementById fetch then Promise JSON Math Array Object String Number Boolean Map Set", ..lang("JavaScript", "JavaScript", &["js", "mjs", "cjs", "jsx"]) },
    Language { strings: "\"", keywords: "true false null", ..lang("JSON", "JSON", &["json", "jsonc", "json5", "geojson", "webmanifest"]) },
    Language { block_comment: Some(("<%--", "--%>")), keywords: "page import include taglib jsp useBean setProperty getProperty forward param request response session out application pageContext config", ..lang("JSP", "Java Server Page (JSP)", &["jsp", "jspf", "tag"]) },
    Language { line_comments: &[";"], strings: "\"'", keywords: "beep big break call cd cls color cookie1 copy debug del display do until else endif endfunction endselect exit flushkb for each next function get gets global gosub goto if include md move password play quit rd redim return run select case set setl setm settime shell sleep small use while loop dim cleareventlog @userid @wksta @domain @date @time @error @lserver @lanroot", case_insensitive: true, extra: &[("\\$\\w+", "variable.other"), ("@\\w+", "constant.language")], ..lang("KiXtart", "", &["kix"]) },
    Language { line_comments: &["%"], strings: "", keywords: "documentclass usepackage begin end section subsection subsubsection chapter paragraph title author date maketitle tableofcontents label ref cite textbf textit emph item itemize enumerate figure table includegraphics caption centering newcommand renewcommand frac sqrt sum int left right", ..lang("LaTeX", "LaTeX", &["tex", "ltx", "sty", "cls", "bib"]) },
    Language { line_comments: &[";"], block_comment: Some(("#|", "|#")), strings: "\"", keywords: "defun defmacro defvar defparameter defconstant defclass defmethod defgeneric lambda let let* flet labels if when unless cond case and or not progn prog1 setq setf loop do dolist dotimes return return-from format list car cdr cons append mapcar funcall apply quote nil t", ..lang("Lisp", "Lisp", &["lisp", "lsp", "cl", "el", "fasl"]) },
    Language { line_comments: &["--"], block_comment: Some(("--[[", "]]")), keywords: "and break do else elseif end false for function goto if in local nil not or repeat return then true until while print pairs ipairs require table string math os io type tostring tonumber setmetatable getmetatable self", ..lang("Lua", "Lua", &["lua", "luau", "rockspec"]) },
    Language { line_comments: &["#"], strings: "\"'", keywords: "all clean install test ifeq ifneq ifdef ifndef else endif include define endef export override vpath PHONY CC CXX CFLAGS CXXFLAGS LDFLAGS LDLIBS wildcard patsubst shell foreach addprefix addsuffix", files: &["makefile", "gnumakefile", "makefile.am", "makefile.in"], ..lang("Makefile", "Makefile", &["mk", "mak", "make"]) },
    Language { line_comments: &["%"], block_comment: Some(("%{", "%}")), strings: "'\"", keywords: "break case catch classdef continue else elseif end for function global if otherwise parfor persistent return spmd switch try while disp fprintf plot figure zeros ones size length numel find sum mean max min abs sqrt linspace", ..lang("MATLAB", "MATLAB", &["m", "mat"]) },
    Language { line_comments: &["%", "//"], strings: "\"'", keywords: "TRAP FCMP FUN FEQL FADD FIX FSUB FIXU FLOT FLOTI FLOTU FLOTUI SFLOT SFLOTI SFLOTU SFLOTUI FMUL FCMPE FUNE FEQLE FDIV FSQRT FREM FINT MUL MULI MULU MULUI DIV DIVI DIVU DIVUI ADD ADDI ADDU ADDUI SUB SUBI SUBU SUBUI CMP CMPI CMPU CMPUI NEG NEGI NEGU NEGUI SL SLI SLU SLUI SR SRI SRU SRUI BN BZ BP BOD BNN BNZ BNP BEV PBN PBZ PBP PBOD CSN CSZ CSP CSOD LDB LDBU LDW LDWU LDT LDTU LDO LDOU LDA STB STBU STW STWU STT STTU STO STOU STCO JMP GO PUSHJ PUSHGO POP SAVE UNSAVE GET PUT SET SETH SETMH SETML SETL INCH INCMH INCML INCL OR ORN NOR XOR AND ANDN NAND NXOR LOC GREG IS BYTE WYDE TETRA OCTA PREFIX SWYM RESUME SYNC", case_insensitive: true, extra: &[("\\$\\d+", "variable.other.register")], ..lang("MMIX", "", &["mms", "mmo"]) },
    Language { line_comments: &["#"], block_comment: Some(("#[", "]#")), strings: "\"'", keywords: "addr and as asm bind block break case cast concept const continue converter defer discard distinct div do elif else end enum except export finally for from func if import in include interface is isnot iterator let macro method mixin mod nil not notin object of or out proc ptr raise ref return shl shr static template try tuple type using var when while xor yield echo result true false int string float bool seq", ..lang("Nim", "Nim", &["nim", "nims", "nimble"]) },
    Language { line_comments: &["#", ";"], strings: "\"'", keywords: "Thread ThreadAt Action Time Days Months Dates WeekDays Hours Minutes Load Exec Run ShowMessage QueryBox Var If Else EndIf GoTo Exit Quit Sleep Kill WinActivate WinClose WinMinimize WinMaximize WinHide WinShow SendKeys Shutdown Reboot RunOnce AsService NoLog NoDel StartIn Hidden Minimized Maximized Normal", case_insensitive: true, ..lang("nnCron", "", &["tab", "spf"]) },
    Language { line_comments: &[";", "#"], block_comment: Some(("/*", "*/")), keywords: "Name OutFile InstallDir RequestExecutionLevel Section SectionEnd Function FunctionEnd SetOutPath File WriteUninstaller WriteRegStr DeleteRegKey CreateShortCut CreateDirectory Delete RMDir MessageBox Exec ExecWait StrCmp IntCmp Goto Return Call Push Pop Var Page UninstPage include define ifdef endif insertmacro MUI_PAGE_WELCOME", case_insensitive: true, ..lang("NSIS", "NSIS", &["nsi", "nsh"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), keywords: "auto break case char const continue default do double else enum extern float for goto if int long register return short signed sizeof static struct switch typedef union unsigned void volatile while interface implementation end protocol property synthesize dynamic selector encode class public private protected package try catch finally throw self super nil Nil YES NO id BOOL NSString NSArray NSDictionary NSObject import autoreleasepool strong weak nonatomic", ..lang("Objective-C", "Objective-C", &["mm"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), strings: "\"'", keywords: "and as break case cast class datatype else end equals exit false for function goto if in inherits interface is isnot loop new not nothing object or override package private public repeat return script super switch this true type until void while Assoc Boolean Date Dynamic Integer List Real String DAPI CAPI Object", case_insensitive: true, ..lang("OScript", "", &["osx", "e"]) },
    Language { line_comments: &["//"], block_comment: Some(("{", "}")), strings: "'", keywords: "and array as asm begin case class const constructor destructor div do downto else end except exports file finalization finally for function goto if implementation in inherited initialization inline interface is label library mod nil not object of or out packed private procedure program property protected public published raise record repeat set shl shr string then threadvar to try type unit until uses var while with xor integer real boolean char writeln readln true false result", case_insensitive: true, ..lang("Pascal", "Pascal", &["pas", "pp", "dpr", "lpr", "inc", "dfm"]) },
    Language { line_comments: &["#"], keywords: "my our local sub if elsif else unless while until for foreach do last next redo return use require package print printf say die warn open close chomp chop split join push pop shift unshift keys values each defined undef exists delete scalar ref bless qw qq eq ne lt gt le ge and or not strict warnings", ..lang("Perl", "Perl", &["pl", "pm", "t", "pod", "perl"]) },
    Language { line_comments: &["//", "#"], block_comment: Some(("/*", "*/")), keywords: "abstract and array as break callable case catch class clone const continue declare default do echo else elseif empty enddeclare endfor endforeach endif endswitch endwhile enum extends final finally fn for foreach function global goto if implements include include_once instanceof insteadof interface isset list match namespace new null or print private protected public readonly require require_once return static switch this throw trait true false try unset use var while xor yield", ..lang("PHP", "PHP", &["php", "php3", "php4", "php5", "phtml", "phps"]) },
    Language { line_comments: &["%"], strings: "", keywords: "moveto lineto rmoveto rlineto curveto rcurveto arc arcn closepath newpath stroke fill eofill clip gsave grestore setlinewidth setrgbcolor setgray setcmykcolor translate scale rotate show showpage findfont scalefont setfont def dup pop exch roll index copy if ifelse for repeat loop exit begin end dict array string add sub mul div mod neg abs true false", extra: &[("\\([^)]*\\)", "string.quoted.other"), ("/[^\\s/\\[\\]{}()<>%]+", "variable.other.name")], ..lang("PostScript", "", &["ps", "eps", "ai"]) },
    Language { line_comments: &["#"], block_comment: Some(("<#", "#>")), keywords: "begin break catch class continue data define do dynamicparam else elseif end enum exit filter finally for foreach from function hidden if in param process return static switch throw trap try until using var while workflow Write-Host Write-Output Get-ChildItem Get-Content Set-Content Get-Item Set-Location Get-Process Start-Process Invoke-WebRequest Import-Module ForEach-Object Where-Object Select-Object Sort-Object New-Object -eq -ne -gt -lt -ge -le -like -notlike -match -notmatch -and -or -not $true $false $null", case_insensitive: true, extra: &[("\\$[\\w:]+", "variable.other")], ..lang("PowerShell", "", &["ps1", "psm1", "psd1"]) },
    Language { line_comments: &[";"], strings: "\"'", keywords: "And Break Case CompilerElse CompilerEndIf CompilerIf Continue Data DataSection Debug Declare DeclareModule Default Define Dim Else ElseIf End EndDataSection EndDeclareModule EndEnumeration EndIf EndInterface EndModule EndProcedure EndSelect EndStructure EndWith Enumeration ForEach For Next Global Gosub Goto If IncludeFile Interface Module NewList NewMap Not Or Procedure ProcedureReturn Protected Repeat Return Select Shared Static Step Structure To Until Wend While With XIncludeFile XOr OpenWindow ButtonGadget TextGadget WaitWindowEvent EventGadget MessageRequester Debug", case_insensitive: true, extra: &[("#\\w+", "constant.language")], ..lang("PureBasic", "", &["pb", "pbi", "pbf"]) },
    Language { line_comments: &["#"], keywords: "and as assert async await break class continue def del elif else except False finally for from global if import in is lambda match case None nonlocal not or pass raise return self True try while with yield print len range open str int float list dict set tuple isinstance super __init__ __name__ __main__", ..lang("Python", "Python", &["py", "pyw", "pyi", "pyx", "gyp", "rpy", "sconstruct", "sconscript"]) },
    Language { line_comments: &["#"], keywords: "if else repeat while function for in next break TRUE FALSE NULL Inf NaN NA return library require c list data.frame vector matrix print paste cat length seq rep sum mean sd apply lapply sapply plot ggplot", ..lang("R", "R", &["r", "rprofile", "rhistory"]) },
    Language { line_comments: &[";"], strings: "\"", keywords: "REBOL Red func function does has make object! context if either unless switch case while until loop repeat foreach forall forever break return exit print probe prin form mold join append insert remove clear copy first second last next back head tail find select pick poke length? empty? none true false on off yes no not and or xor do reduce compose load save read write view layout", case_insensitive: true, extra: &[("\\{[^}]*\\}", "string.quoted.other"), ("\\b[\\w\\-]+:", "entity.name.function")], ..lang("Rebol", "", &["r2", "r3", "reb", "rebol", "red", "reds"]) },
    Language { line_comments: &[";"], strings: "\"", keywords: "dword qword hex hex(0) hex(1) hex(2) hex(7) hex(b) Windows Registry Editor Version REGEDIT4", case_insensitive: true, extra: &[("^\\s*\\[-?HKEY_[^\\]]*\\]", "entity.name.section"), ("^\\s*@(?==)", "variable.other")], ..lang("Registry", "", &["reg"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), strings: "\"", keywords: "ACCELERATORS AUTO3STATE AUTOCHECKBOX AUTORADIOBUTTON BEGIN BITMAP BLOCK CAPTION CHARACTERISTICS CHECKBOX CLASS COMBOBOX CONTROL CTEXT CURSOR DEFPUSHBUTTON DIALOG DIALOGEX DISCARDABLE EDITTEXT END EXSTYLE FILEFLAGS FILEFLAGSMASK FILEOS FILESUBTYPE FILETYPE FILEVERSION FONT GROUPBOX ICON LANGUAGE LISTBOX LTEXT MENU MENUEX MENUITEM MESSAGETABLE POPUP PRODUCTVERSION PUSHBOX PUSHBUTTON RADIOBUTTON RCDATA RTEXT SCROLLBAR SEPARATOR STATE3 STRINGTABLE STYLE VALUE VERSION VERSIONINFO VIRTKEY WS_CHILD WS_VISIBLE WS_TABSTOP WS_BORDER WS_CAPTION WS_SYSMENU DS_MODALFRAME", extra: &[("^\\s*#\\s*\\w+.*$", "keyword.other.directive")], ..lang("Resource file", "", &["rc", "rc2", "rct", "dlg"]) },
    Language { line_comments: &["#"], keywords: "alias and begin break case class def defined? do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true undef unless until when while yield require require_relative attr_accessor attr_reader puts print each map select reject include extend private protected public lambda proc", files: &["rakefile", "gemfile", "vagrantfile"], ..lang("Ruby", "Ruby", &["rb", "rbw", "rake", "gemspec", "ru", "erb"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), strings: "\"", keywords: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64 bool char str String Vec Option Some None Result Ok Err Box Rc Arc println format vec derive impl", ..lang("Rust", "Rust", &["rs"]) },
    Language { line_comments: &[";"], block_comment: Some(("#|", "|#")), strings: "\"", keywords: "define lambda let let* letrec if cond case else and or not begin do when unless set! quote quasiquote unquote define-syntax syntax-rules let-syntax call-with-current-continuation call/cc dynamic-wind values call-with-values car cdr cons list append map for-each apply null? pair? list? eq? eqv? equal? display newline vector string #t #f", extra: &[("#[tf]\\b", "constant.language")], ..lang("Scheme", "", &["scm", "ss", "sld", "sls", "sps"]) },
    Language { line_comments: &["#"], keywords: "if then else elif fi case esac for select while until do done in function return exit break continue local export readonly declare unset shift source alias echo printf read cd pwd test set trap eval exec true false", files: &[".bashrc", ".bash_profile", ".profile", ".zshrc", "pkgbuild"], ..lang("Shell", "Bourne Again Shell (bash)", &["sh", "bash", "zsh", "ksh", "csh", "ash", "dash", "fish"]) },
    Language { block_comment: Some(("\"", "\"")), strings: "'", keywords: "self super nil true false thisContext ifTrue: ifFalse: ifTrue:ifFalse: whileTrue: whileFalse: timesRepeat: to:do: do: collect: select: reject: inject:into: detect: printString displayNl printNl new subclass: instanceVariableNames: classVariableNames: package: category: Transcript show: cr Object String Array OrderedCollection Dictionary Set Symbol", extra: &[("#\\w+:?", "constant.other.symbol"), ("\\$.", "constant.character")], ..lang("Smalltalk", "", &["st", "sm"]) },
    Language { line_comments: &["*", ";"], strings: "\"'", keywords: ".model .subckt .ends .end .include .lib .param .options .op .tran .ac .dc .noise .tf .four .print .plot .probe .meas .measure .step .ic .nodeset .temp .global .func .control .endc dc ac sin pulse pwl exp sffm res cap ind vdc idc", case_insensitive: true, extra: &[("^\\s*[RCLVIDQMJXEFGHBKSTW]\\w*", "entity.name.tag")], ..lang("SPICE", "", &["cir", "sp", "spi", "spice", "net", "ckt"]) },
    Language { line_comments: &["--", "#"], block_comment: Some(("/*", "*/")), strings: "'\"`", keywords: "SELECT FROM WHERE AND OR NOT INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE ALTER DROP INDEX VIEW TRIGGER PROCEDURE FUNCTION DATABASE PRIMARY KEY FOREIGN REFERENCES UNIQUE DEFAULT NULL IS IN LIKE BETWEEN JOIN INNER LEFT RIGHT OUTER FULL ON AS GROUP BY ORDER HAVING LIMIT OFFSET UNION ALL DISTINCT CASE WHEN THEN ELSE END EXISTS COUNT SUM AVG MIN MAX INTEGER INT VARCHAR TEXT DATE BOOLEAN BEGIN COMMIT ROLLBACK TRANSACTION", case_insensitive: true, ..lang("SQL", "SQL", &["sql", "ddl", "dml", "psql", "mysql", "sqlite"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), strings: "\"", keywords: "actor any as associatedtype async await break case catch class continue default defer deinit do else enum extension fallthrough false fileprivate final for func guard if import in init inout internal is lazy let mutating nil open operator override private protocol public repeat rethrows return self Self static struct subscript super switch throw throws true try typealias var weak where while Int Double Float String Bool Array Dictionary Optional print some", ..lang("Swift", "Swift", &["swift"]) },
    Language { strings: "", ..lang("S-Record", "", &["srec", "s19", "s28", "s37", "mot", "sx"]) },
    Language { line_comments: &["#"], strings: "\"", keywords: "after append array break case catch cd close concat continue default else elseif error eval exec exit expr fconfigure file flush for foreach format gets glob global if incr info join lappend lindex linsert list llength lrange lreplace lsearch lsort namespace open package proc puts pwd read regexp regsub rename return scan seek set source split string subst switch tell then time trace unset update uplevel upvar variable vwait while", ..lang("Tcl", "Tcl", &["tcl", "tk", "itcl", "exp"]) },
    Language { strings: "", ..lang("Tektronix HEX", "", &["tek"]) },
    Language { line_comments: &["%"], strings: "", keywords: "def let relax par hbox vbox hskip vskip bye input end else fi ifx ifnum ifdim message font", ..lang("TeX", "TeX", &["dtx", "ins"]) },
    Language { strings: "", ..lang("txt2tags", "", &["t2t"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), strings: "\"'`", keywords: "abstract any as asserts async await bigint boolean break case catch class const constructor continue declare default delete do else enum export extends false finally for from function get if implements import in infer instanceof interface is keyof let module namespace never new null number object of override private protected public readonly return satisfies set static string super switch symbol this throw true try type typeof undefined unique unknown var void while yield console Promise Array Record Partial", ..lang("TypeScript", "TypeScript", &["ts", "tsx", "mts", "cts"]) },
    Language { line_comments: &["'", "Rem "], strings: "\"", keywords: "AddHandler AddressOf Alias And AndAlso As Boolean ByRef Byte ByVal Call Case Catch CBool CByte CChar CDate CDbl CDec Char CInt Class CLng CObj Const Continue CSByte CShort CSng CStr CType CUInt CULng CUShort Date Decimal Declare Default Delegate Dim DirectCast Do Double Each Else ElseIf End EndIf Enum Erase Error Event Exit False Finally For Friend Function Get GetType Global GoSub GoTo Handles If Implements Imports In Inherits Integer Interface Is IsNot Let Lib Like Long Loop Me Mod Module MustInherit MustOverride MyBase MyClass Namespace Narrowing New Next Not Nothing NotInheritable NotOverridable Object Of On Operator Option Optional Or OrElse Overloads Overridable Overrides ParamArray Partial Private Property Protected Public RaiseEvent ReadOnly ReDim RemoveHandler Resume Return SByte Select Set Shadows Shared Short Single Static Step Stop String Structure Sub SyncLock Then Throw To True Try TryCast TypeOf UInteger ULong UShort Using Variant Wend When While Widening With WithEvents WriteOnly Xor MsgBox Debug Print", case_insensitive: true, ..lang("Visual Basic", "", &["vb", "vbs", "vba", "bas", "cls", "frm", "ctl", "dsr"]) },
    Language { line_comments: &["%"], block_comment: Some(("/*", "*/")), strings: "\"'", keywords: "implement end open class interface constants domains predicates facts clauses goal namespace inherits supports monitor guard resolve delegate properties determ procedure nondeterm multi failure erroneous anyflow if then else elseif foreach do try catch finally not and or fail succeed true false string integer real char unsigned boolean stdio write writef nl", case_insensitive: false, extra: &[("^\\s*#\\w+.*$", "keyword.other.directive")], ..lang("Visual Prolog", "", &["pro", "cl", "i", "pack", "ph"]) },
    Language { line_comments: &["--"], strings: "\"", keywords: "abs access after alias all and architecture array assert attribute begin block body buffer bus case component configuration constant disconnect downto else elsif end entity exit file for function generate generic group guarded if impure in inertial inout is label library linkage literal loop map mod nand new next nor not null of on open or others out package port postponed procedure process pure range record register reject rem report return rol ror select severity signal shared sla sll sra srl subtype then to transport type unaffected units until use variable wait when while with xnor xor std_logic std_logic_vector integer boolean rising_edge ieee", case_insensitive: true, ..lang("VHDL", "VHDL", &["vhd", "vhdl", "vho", "vht"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), strings: "\"", keywords: "always always_comb always_ff always_latch and assign automatic begin case casex casez cell config deassign default defparam design disable edge else end endcase endconfig endfunction endgenerate endmodule endprimitive endspecify endtable endtask event for force forever fork function generate genvar if ifnone initial inout input integer join localparam logic macromodule module nand negedge nor not or output parameter posedge primitive real reg release repeat signed specify specparam supply0 supply1 table task time tri tri0 tri1 triand trior trireg unsigned wait wand while wire wor xnor xor", ..lang("Verilog", "Verilog", &["v", "vh", "sv", "svh"]) },
    Language { block_comment: Some(("<!--", "-->")), ..lang("XML", "XML", &["xml", "xsd", "xsl", "xslt", "svg", "rss", "atom", "plist", "xaml", "csproj", "vcxproj", "props", "targets", "resx", "kml", "gpx", "wsdl", "ui", "qrc", "glade"]) },
    Language { line_comments: &["#"], keywords: "true false null yes no on off", ..lang("YAML", "YAML", &["yaml", "yml"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), strings: "\"'`", keywords: "break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var true false nil iota int int64 string bool byte rune error float64 make new len cap append fmt Println", ..lang("Go", "Go", &["go"]) },
    Language { line_comments: &["//"], block_comment: Some(("/*", "*/")), keywords: "as break class continue do else false for fun if in interface is null object package return super this throw true try typealias typeof val var when while by catch constructor delegate dynamic field file finally get import init param property receiver set setparam where actual abstract annotation companion const crossinline data enum expect external final infix inline inner internal lateinit noinline open operator out override private protected public reified sealed suspend tailrec vararg println listOf mapOf", ..lang("Kotlin", "Kotlin", &["kt", "kts"]) },
    Language { line_comments: &["#"], keywords: "true false", ..lang("TOML", "TOML", &["toml", "lock"]) },
    Language { strings: "", ..lang("Markdown", "Markdown", &["md", "markdown", "mdown", "mkd"]) },
    Language { line_comments: &["#"], keywords: "FROM RUN CMD LABEL EXPOSE ENV ADD COPY ENTRYPOINT VOLUME USER WORKDIR ARG ONBUILD STOPSIGNAL HEALTHCHECK SHELL AS", files: &["dockerfile", "containerfile"], ..lang("Dockerfile", "Dockerfile", &["dockerfile"]) },
    Language { strings: "", ..lang("Normal text", "Plain Text", &["txt", "text", "log"]) },
];

pub fn plain() -> &'static Language {
    LANGUAGES.iter().find(|language| language.name == "Normal text").expect("plain text language")
}

pub fn by_name(name: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|language| language.name.eq_ignore_ascii_case(name))
}

pub fn by_extension(extension: &str) -> Option<&'static Language> {
    let extension = extension.to_lowercase();
    LANGUAGES.iter().find(|language| language.extensions.contains(&extension.as_str()))
}

pub fn detect(path: Option<&Path>, first_line: &str) -> &'static Language {
    if let Some(path) = path {
        let name = path.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
        if let Some(language) = LANGUAGES.iter().find(|language| language.files.contains(&name.as_str())) {
            return language;
        }
        if let Some(language) = path.extension().and_then(|extension| by_extension(&extension.to_string_lossy())) {
            if language.name == "Visual Basic" && name.ends_with(".bas") && first_line.trim_start().starts_with('#') {
                return by_name("FreeBASIC").unwrap_or(language);
            }
            return language;
        }
    }
    let line = first_line.trim();
    if let Some(shebang) = line.strip_prefix("#!") {
        let program = shebang.split_whitespace().map(|part| part.rsplit('/').next().unwrap_or(part)).find(|part| *part != "env").unwrap_or("");
        let found = match program {
            p if p.starts_with("python") => "Python",
            p if p.starts_with("perl") => "Perl",
            p if p.starts_with("ruby") => "Ruby",
            p if p.starts_with("node") || p.starts_with("deno") => "JavaScript",
            p if p.starts_with("php") => "PHP",
            p if p.starts_with("lua") => "Lua",
            p if p.starts_with("tclsh") || p.starts_with("wish") => "Tcl",
            "escript" => "Erlang",
            "pwsh" => "PowerShell",
            _ => "Shell",
        };
        return by_name(found).unwrap_or_else(plain);
    }
    if line.starts_with("<?xml") {
        return by_name("XML").unwrap_or_else(plain);
    }
    if line.to_lowercase().starts_with("<!doctype html") || line.to_lowercase().starts_with("<html") {
        return by_name("HTML").unwrap_or_else(plain);
    }
    if line.starts_with("Windows Registry Editor") || line.starts_with("REGEDIT4") {
        return by_name("Registry").unwrap_or_else(plain);
    }
    plain()
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn id(language: &Language) -> String {
    language.name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

fn special(language: &Language, scope: &str) -> Option<String> {
    let rules: Vec<(&str, Vec<&str>)> = match language.name {
        "Intel HEX" => vec![(
            "^(:)([0-9A-Fa-f]{2})([0-9A-Fa-f]{4})([0-9A-Fa-f]{2})([0-9A-Fa-f]*?)([0-9A-Fa-f]{2})\\s*$",
            vec!["punctuation.definition", "constant.numeric", "entity.name.function", "keyword.control", "string.unquoted", "comment.line"],
        )],
        "S-Record" => vec![
            ("^(S[0159])([0-9A-Fa-f]{2})([0-9A-Fa-f]{4})([0-9A-Fa-f]*?)([0-9A-Fa-f]{2})\\s*$", vec!["keyword.control", "constant.numeric", "entity.name.function", "string.unquoted", "comment.line"]),
            ("^(S[28])([0-9A-Fa-f]{2})([0-9A-Fa-f]{6})([0-9A-Fa-f]*?)([0-9A-Fa-f]{2})\\s*$", vec!["keyword.control", "constant.numeric", "entity.name.function", "string.unquoted", "comment.line"]),
            ("^(S[37])([0-9A-Fa-f]{2})([0-9A-Fa-f]{8})([0-9A-Fa-f]*?)([0-9A-Fa-f]{2})\\s*$", vec!["keyword.control", "constant.numeric", "entity.name.function", "string.unquoted", "comment.line"]),
        ],
        "Tektronix HEX" => vec![(
            "^(%)([0-9A-Fa-f]{2})([0-9A-Fa-f])([0-9A-Fa-f]{2})([0-9A-Fa-f])([0-9A-Fa-f]*)\\s*$",
            vec!["punctuation.definition", "constant.numeric", "keyword.control", "comment.line", "entity.name.function", "string.unquoted"],
        )],
        "txt2tags" => vec![
            ("^%.*$", vec!["comment.line"]),
            ("^\\s*(=+|\\++)[^=+].*?(=+|\\++)\\s*$", vec!["markup.heading"]),
            ("\\*\\*[^*]+\\*\\*", vec!["markup.bold"]),
            ("//[^/]+//", vec!["markup.italic"]),
            ("__[^_]+__", vec!["markup.underline"]),
            ("``[^`]+``", vec!["markup.raw"]),
            ("^\\s*[-+:] ", vec!["markup.list"]),
            ("\\[[^\\]]+\\]", vec!["markup.underline.link"]),
        ],
        _ => return None,
    };
    let mut yaml = format!(
        "%YAML 1.2\n---\nname: {}\nfile_extensions: [{}]\nscope: {scope}\ncontexts:\n  main:\n",
        quote(language.name),
        language.extensions.iter().map(|extension| quote(extension)).collect::<Vec<_>>().join(", ")
    );
    for (pattern, scopes) in rules {
        yaml.push_str(&format!("    - match: {}\n", quote(pattern)));
        if scopes.len() == 1 {
            yaml.push_str(&format!("      scope: {}\n", scopes[0]));
        } else {
            yaml.push_str("      captures:\n");
            for (index, name) in scopes.iter().enumerate() {
                yaml.push_str(&format!("        {}: {}\n", index + 1, name));
            }
        }
    }
    Some(yaml)
}

pub fn grammar(language: &Language) -> Option<String> {
    if !language.syntax.is_empty() {
        return None;
    }
    let scope = format!("source.mimir.{}", id(language));
    if let Some(yaml) = special(language, &scope) {
        return Some(yaml);
    }
    let flags = if language.case_insensitive { "(?i)" } else { "" };
    let mut main = String::new();
    let mut contexts = String::new();
    let mut rule = |pattern: String, body: String| {
        main.push_str(&format!("    - match: {}\n{}", quote(&pattern), body));
    };
    if let Some((open, close)) = language.block_comment {
        rule(format!("{flags}{}", regex::escape(open)), "      push: block_comment\n".into());
        contexts.push_str(&format!(
            "  block_comment:\n    - meta_scope: comment.block\n    - match: {}\n      pop: true\n",
            quote(&format!("{flags}{}", regex::escape(close)))
        ));
    }
    for marker in language.line_comments {
        let marker = marker.trim_end();
        let boundary = if marker.chars().all(|c| c.is_alphanumeric()) { "\\b" } else { "" };
        rule(format!("{flags}{}{boundary}.*$", regex::escape(marker)), "      scope: comment.line\n".into());
    }
    for (index, quote_char) in language.strings.chars().enumerate() {
        let escaped = regex::escape(&quote_char.to_string());
        rule(escaped.clone(), format!("      push: string_{index}\n"));
        contexts.push_str(&format!(
            "  string_{index}:\n    - meta_scope: string.quoted\n    - match: '\\\\.'\n      scope: constant.character.escape\n    - match: {}\n      pop: true\n    - match: '$'\n      pop: true\n",
            quote(&escaped)
        ));
    }
    for (pattern, scope_name) in language.extra {
        rule(format!("{flags}{pattern}"), format!("      scope: {scope_name}\n"));
    }
    let words: Vec<String> = language
        .keywords
        .split_whitespace()
        .filter(|word| !word.is_empty())
        .map(|word| regex::escape(word))
        .collect();
    if !words.is_empty() {
        let mut sorted = words.clone();
        sorted.sort_by_key(|word| std::cmp::Reverse(word.len()));
        rule(
            format!("{flags}(?<![\\w$@#.\\-])({})(?![\\w\\-])", sorted.join("|")),
            "      scope: keyword.control\n".into(),
        );
    }
    rule("\\b(0[xX][0-9A-Fa-f]+|\\d+(\\.\\d+)?([eE][+-]?\\d+)?)\\b".into(), "      scope: constant.numeric\n".into());
    Some(format!(
        "%YAML 1.2\n---\nname: {}\nfile_extensions: [{}]\nscope: {scope}\ncontexts:\n  main:\n{main}{contexts}",
        quote(language.name),
        language.extensions.iter().map(|extension| quote(extension)).collect::<Vec<_>>().join(", ")
    ))
}

pub fn indent_openers(language: &Language) -> &'static str {
    match language.name {
        "Python" | "Nim" | "CoffeeScript" | "YAML" => ":{[(",
        _ => "{[(",
    }
}

pub fn indent_folding(language: &Language) -> bool {
    matches!(language.name, "Python" | "Nim" | "CoffeeScript" | "YAML" | "Haskell" | "Makefile" | "Markdown" | "txt2tags" | "Normal text")
}

pub fn menu_groups() -> Vec<(char, Vec<&'static str>)> {
    let mut names: Vec<&'static str> = LANGUAGES.iter().map(|language| language.name).filter(|name| *name != "Normal text").collect();
    names.sort_by_key(|name| name.to_lowercase());
    let mut groups: Vec<(char, Vec<&'static str>)> = Vec::new();
    for name in names {
        let letter = name.chars().next().unwrap_or('?').to_ascii_uppercase();
        match groups.last_mut() {
            Some((current, list)) if *current == letter => list.push(name),
            _ => groups.push((letter, vec![name])),
        }
    }
    groups
}
