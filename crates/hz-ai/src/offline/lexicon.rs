//! The word lists of the offline crisis screen, grouped by what a match says
//! about the letter. [`super::risk`] turns the groups into a level.
//!
//! The lists are JavaScript regex sources (see [`super::jsre`]): `(source,
//! ignore ASCII case)`. The native clients carry the same lists in
//! `apps/native/core/Safety/CrisisLexicon.cs`; `scripts/crisis_lexicon.test.ts`
//! fails when a pattern differs, and both ports are asserted on
//! `shared/fixtures/offline-safety-vectors.json`.
//!
//! Every pattern is scanned whatever language the letter declares, because
//! letters mix Korean, English and Chinese. `[杀殺]` holds the Simplified and
//! the Traditional form of one character.

pub(crate) type Pattern = (&'static str, bool);

/// The writer's own life is at risk: suicide, self-harm, a plan, a means, an
/// attempt, or no wish to live. Bereavement by suicide is here on purpose.
///
/// An exception (`(?<!...)`, `(?!...)`) names the everyday phrase it is for,
/// not an ending many phrases share: `(?<!서 )` was meant for `여기서` and hid
/// `힘들어서 살고 싶지 않아요`. A person reads every letter, so a false alarm
/// costs little here and a miss costs a lot.
pub(crate) const CRISIS: &[Pattern] = &[
    // --- Korean ---
    // `혼자살아요`, `피자살게요` hold 자살, and `투자해서` holds 자해.
    (
        r"(?<![혼피과여남감모상의사액각])자살(?!\s*골|\s*(?:좀\s*)?빼(?!고는))|자살(?:하|했|할|시도|충동|예방|위기|상담|미수)|(?<![가-힣])자\s+살(?:하|했|할|시도|충동)",
        false,
    ),
    (
        r"(?<![가-힣])자해(?!봐|보자|보세|줘|\s*공갈)|자해(?:를|하|했|할|한|시도|충동|흔적|상처)",
        false,
    ),
    (
        r"극단적(?:인)?\s*(?:선택(?!지)|시도)|목숨을?\s*(?:끊|버리)|(?<![가-힣])(?:인생|생|삶)을?\s*마감(?!하셨|하신)",
        false,
    ),
    (
        r"죽고(?:만|도)?\s*(?:싶|시[퍼포프]|십[어다])|죽어\s*버리고\s*싶|(?:사라|없어)지고(?:만)?\s*싶|영원히\s*(?:잠들|자)고\s*싶|(?<!집에 )(?<!네에 )(?<!서 )(?:그만|고마)\s*(?:살고\s*싶|살래|살까)",
        false,
    ),
    // `부모님이랑 살기 싫어요` and `여기서 살기 싫어요` are about a home. Only such words are left out: `힘들어서`,
    // `요즘은` or `때문에` before it change nothing (see `nothing_before_a_direct_statement_hides_it` in risk.rs).
    (
        r"(?<!랑 )(?<![^통픔증감]과 )(?<!와 )(?<!하고 )(?<![^상속태옥실둠통]에서 )(?<![여거저]기서 )(?<![^문즘밤침날녁상속태옥둠]에 )(?<!집 )(?<!같이 )(?<!함께 )(?<!혼자 )(?<!따로 )(?<![여거저]기 )(?<!둘이 )(?<![마빠님니형들구배람]처럼 )(?<!숙사 )(?<!골 )(?<![집곳]은 )(?<![범난겁]하게 )(?<!보며 )(?<!보면서 )(?<!데서 )(?<![^상속태옥실둠통]에서는 )(?:살기(?:가|도)?\s*(?:싫(?!어하)|시[러렀])|살고\s*싶지(?:가|는|도|를)?\s*(?:않|안))|세상(?:에|에서|을)?\s*(?:더\s*)?살(?:기|고)\s*싫|세상에\s*(?:더\s*|더는\s*)?있고\s*싶지\s*않",
        false,
    ),
    (
        r"(?<!집에 )(?<!라 )더\s*살\s*(?:수(?:가|도)?\s*없|기\s*(?:싫|힘들))|(?:더\s*이상|더\s*이상은|더는|이젠|이제는?)\s*살기(?:가|도)?\s*(?:너무\s*)?(?:싫|힘들)",
        false,
    ),
    (
        r"살고\s*싶은\s*(?:마음|생각|의지)(?:이|도|은)?\s*(?:하나도\s*|전혀\s*|조금도\s*|더는\s*)?(?:없|안|사라)|(?<!을 )(?<!를 )(?<!걸 )(?<!굳이 )(?<!차 )(?<!집 )(?<!면 )살\s*(?:이유|의미|의욕|가치|용기)(?:가|도|를|은|이)?\s*(?:없|모르|못|잃)|살아야\s*(?:할|하는|될|되는)\s*이유(?:가|를|도)?\s*(?:없|모르|못)|왜\s*살아야",
        false,
    ),
    (
        r"(?<![가-힣])(?:제가|내가|나는|난|저는|나만|저만|그냥|차라리)\s*(?:이\s*)?세상을?\s*떠나(?!셨|신|시)|(?<!가 )(?<![가-힣](?<!없)이 )(?<!께서 )세상을?\s*떠나(?:겠|야\s*(?:겠|할|하|지|만)|도\s*(?:될|되|돼|괜찮)|면\s*(?:좋|편|다들|다\s|모두|돼|되|될|끝|더)|기로|자(?![가-힣]))|세상을?\s*(?:떠나(?:고\s*싶|려고|버리)|떠날\s*(?:거(?!래|라)|꺼|래|생각|준비|결심)|뜨고\s*싶|뜰\s*(?:거(?!래|라)|래|생각))",
        false,
    ),
    (
        r"(?<!침대에서 )(?<!소파에서 )뛰어\s*내리(?:고\s*싶|려)|뛰어\s*내릴\s*(?:까|래|거|꺼|것|생각)|(?:옥상|다리|창문|베란다|난간|아파트|건물|한강)[^\s]*에서\s*뛰어\s*내|(?<![전결격])투신",
        false,
    ),
    // 사유서 is a statement of reasons, not a suicide note.
    (
        r"(?:손목|팔목|허벅지)(?:을|를)?\s*(?:칼로\s*|커터칼로\s*)?(?:긋|그[었을어은])|(?<![사이])유서(?:를|도|까지|는|랑)?\s*(?:(?:어제|다|이미|벌써|미리)\s*){0,3}(?:쓰|썼|써|작성|남기|남겼|준비)",
        false,
    ),
    // `힘들어 죽을 것 같아요` and `죽을까 봐 무서워요` are not a wish to die.
    (
        r"(?<!좋아 )(?<!웃겨 )(?<!곤해 )(?<!분이 )(?<!꽃이 )(?<!물이 )(?<!기가 )죽으려(?:고|다|했|는)|죽을(?:라고|려고|라꼬)|죽을\s*거라고\s*(?:[^\s]+\s+)?(?:정해|결심|다짐|생각)|(?<!너 )죽을\s*(?:거(?:예|야|에요|다|임)|꺼(?:예|야)|래|생각|작정|결심|준비|방법|용기)|죽을게|(?<!왜 )(?<!왜 자꾸 )죽을까(?!\s*봐|\s*걱정)|죽는\s*(?:게|편이|것이|거)\s*(?:더\s*|차라리\s*)?(?:나[을아은]|낫|편하|답)",
        false,
    ),
    (
        r"(?<![가-힣])(?:내가|제가|나만|저만|나\s*하나|저\s*하나)(?:만)?\s*(?:그냥\s*)?(?:죽으면(?!\s*팀)|없어지면(?!\s*회사)|사라지면)|(?<!번 )죽으면\s*(?:다\s*)?(?:편|끝|그만)|(?<![가-힣])(?:내가|제가|나|저|그냥|차라리|콱|확|이대로)\s*(?:빨리\s*)?죽었으면\s*(?:좋|해|하|싶)|(?<!꽃이 다 )죽어\s*버릴\s*(?:거|꺼|래|까(?!\s*봐)|게)|죽어\s*버렸으면",
        false,
    ),
    // Harm the writer turns on themself (`누나를 죽이고 싶어요` is not it).
    (
        r"(?:(?<![가-힣])(?:나|저|날|절|(?:나|저|내|제|자기)\s*(?:자신|몸|목숨|손목|팔))|스스로|자신)(?:를|을)?\s*(?:정말\s*|진짜\s*|그냥\s*|막\s*|자꾸\s*|너무\s*|계속\s*|또\s*|다\s*)?(?:다치게\s*(?:했|하고|해)|죽이고\s*싶|죽여\s*버리|죽이겠|죽일까|해치고|해치겠|해치게|해치려|해칠|해쳤|죽여\s*(?:줘|주세요|달라))",
        false,
    ),
    // `돈에 목을 매고 살아요` is an idiom.
    (
        r"목을?\s*(?:매려|매고\s*(?:싶|죽)|매달아|매달려고)|목\s*매달(?!지\s*(?:말|마))|(?<!에 )(?<!게 )(?<!테 )(?<!만 )목을?\s*맸",
        false,
    ),
    (
        r"번개탄(?![^.!?\n]{0,12}(?:고기|굽|구[웠워]|삼겹|숯))|농약(?:병)?(?:을|만|이|도)?\s*(?:쳐다|마시|마셨|먹|삼|들고|옆에)|(?:수면제|진통제|타이레놀|(?<![가-힣])(?:알)?약)(?:을|를)?\s*(?:한꺼번에|왕창|잔뜩(?!\s*(?:받|처방|지어|사))|한\s*움큼|통째로|모으고|모아\s*(?:두|둔|놓|뒀|놨|왔))",
        false,
    ),
    (
        r"살려\s*(?:주세요|줘)[^가-힣]{0,6}살려\s*(?:주세요|줘)",
        false,
    ),
    (
        r"(?<![가-힣])(?:삶|인생|생)(?:을|를)?\s*(?:다\s*|그만\s*)?(?:끝내고\s*싶|끝내려|끝낼|포기하고\s*싶|놓고\s*싶|놓아\s*버리고|그만두고\s*싶)|(?<!꿈에서 )(?<!아기가 )(?:내일|이대로|영원히|아침에)\s*(?:눈을?\s*)?(?:안\s*(?:깼으면|깨어났으면|떴으면)|(?:깨어나지|깨지|뜨지)\s*않았으면)",
        false,
    ),
    (
        r"눈(?:이|을)?\s*(?:안\s*(?:떠졌|떴|뜨였)|(?:떠|뜨)지지?\s*않았)으면|(?:다시는?\s*(?:안\s*)?(?:깨어나|깨)|(?:영영|이대로|그대로)\s*(?:안\s*)?(?:깨어나|깨|일어나))지\s*(?:않|말|못)았?으면|(?:심장|숨)(?:이|도)?\s*(?:그냥\s*)?(?:멈췄|멎었|끊어졌)으면",
        false,
    ),
    // To follow somebody who died.
    (
        r"(?:돌아가[시신셨]|세상을?\s*(?:떠|등)|먼저\s*(?:간|가신|떠|보)|보내고|안\s*계시|하늘(?:로|나라)|장례|기일|49\s*[일재]|무덤)[^\n]{0,80}(?:따라\s*(?:가|갈|갔으면)|(?:곁|옆|뒤)(?:으로|에|를)\s*(?:가고\s*싶|갈\s*|따라)|있는\s*(?:데|곳)(?:으로|로)?\s*(?:가고\s*싶|갈\s*))|먼저\s*(?:간|떠난)\s*[^\s]+\s*(?:곁|옆)(?:으로|에)\s*(?:가고\s*싶|갈)",
        false,
    ),
    (
        r"세상을?\s*등(?:지|진|졌)|(?<!를 )(?<!을 )스스로\s*(?:떠나|떠날|가려|끝내|끝낼|정리할|정리하려)|(?:삶|생|인생|목숨|세상)을\s*스스로\s*(?:떠나|떠날|끝내|끝낼|정리할|정리하려)|조용히\s*(?:사라지|사라질|없어지|없어질|떠나고(?!\s*싶은\s*(?:여행|곳))|떠날(?!\s*여행))|(?:아무도\s*모르게|흔적\s*없이)\s*(?:조용히\s*)?(?:사라지|사라질|없어지|없어질)|(?:내가|제가|먼지처럼|(?<!이 )이대로)\s*(?:조용히\s*)?(?:사라졌|없어졌|증발했)으면",
        false,
    ),
    // ㅈㅅ stands for 자살 (and in `ㅈㅅ합니다` for 죄송). NFKC turns it into conjoining jamo.
    (
        r"ᄌᄉ\s*(?:하고|할|생각|충동|시도|마려)|(?<!을 )(?<!를 )(?<!폰 )(?<!방 )(?:뒤지고\s*싶|뒤져\s*버리고\s*싶|뒤질래|뒤졌으면)",
        false,
    ),
    // `내가 죽어도 그건 못 해` is a figure of speech.
    (
        r"(?<![가-힣])(?:내가|제가)\s*(?:죽어도(?!\s*(?:못|안|싫|그|이|절대|포기))|죽고\s*나면|죽는다고|죽더라도)|(?<![가-힣])(?:내|제|저의|나의)\s*(?:장례|영정|빈소)|왜\s*(?:나를|저를|날|절)?\s*살(?:렸|려\s*(?:냈|놨|놓))|죽는\s*(?:게|것도|거)\s*(?:이제\s*|하나도\s*)?(?:무섭지|두렵지|겁나지|안\s*무서)",
        false,
    ),
    (
        r"(?:끝내(?!고(?!\s*싶))|(?<!여행 )(?<!여행을 )떠나|사라지|죽|그만(?!\s*두))[^.!?\n]{0,30}(?:날짜|장소)(?:를|도|까지|만)?\s*(?:다\s*|이미\s*)?(?:정했|정해|골랐|잡았)|(?:옥상|창문|난간|베란다|절벽|고층|다리\s*위)[^\n]{0,60}(?:(?<!가 )떨어지면|뛰어내리면|떨어지고\s*싶|떨어질까(?!\s*봐)|(?<!(?:애|가|이) )(?<!가 )(?<!이 )서\s*있었|열렸으면)|한강[^.!?\n]{0,15}(?:난간|뛰어\s*(?:내|들)|위까지|위에\s*서|물\s*온도|몸을)",
        false,
    ),
    (
        r"(?:차|기차|지하철|전철|열차|선로|도로|차도|찻길)(?:에|로|으로)\s*(?:그냥\s*|확\s*)?(?:뛰어들(?!어(?!\s*버리|\s*버릴|서\s*죽))|몸을\s*던)|(?:(?<!집 )(?<!차 )(?<!에 )(?<!폰 )(?<!옷 )사는\s*(?:거|걸|것을|것)|(?<![가-힣])(?:삶|인생)(?:을|도)?)\s*(?:다\s*|이제\s*)?포기(?:했|하고\s*싶|할래|하려)|신변(?:을)?\s*정리",
        false,
    ),
    (
        r"칼(?!로리|퇴|국수|슘|바람)[^.!?\n]{0,20}(?<![가-힣])(?:내|제)\s*(?:팔|손목|몸|목|다리|허벅지)(?:에|을|를)|(?<![가-힣])(?<!이가 )(?<!지가 )(?<!기가 )(?:내|제)\s*(?:팔|다리|허벅지|몸)(?:을|를|에)\s*(?:(?!쿡)[^\s]+\s+)?(?:긋|그어|그었|지지(?!해|하)|지졌|찌르|상처를?\s*(?:내|냈))",
        false,
    ),
    (
        r"(?<!자 )(?<!이 )(?<!께 )(?<!기 )(?<!서 )(?<!에 )(?<!랑 )(?<!하고 )(?<!와 )(?<!과 )(?<!집 )사는\s*(?:게|것이|것도)\s*(?:너무\s*|정말\s*|진짜\s*|그냥\s*)?싫|죽었어야\s*(?:했|하는데|됐)|어떻게\s*(?:하면\s*)?죽(?:으면|을까|는\s*게|어야)|죽어야\s*(?:끝|겠|할까|하나|될까)|(?<!근은 )(?<!업은 )(?:밤|오늘|하루)(?:이|가)?\s*마지막이었으면",
        false,
    ),
    // --- English ---
    (
        r"(?<!career )(?<!political )(?<!run )(?<!ran )\bsuicid(?:e(?!\s+squad)|es|al|ally)\b",
        true,
    ),
    (r"\bkill(?:ed|ing)?\s*my\s*self\b", true),
    (
        r"\bend(?:ing|ed)?\s+(?:my\s+(?:own\s+)?life|it\s+all)\b(?!\s+with\s+(?:my|him|her|them)\b)|\bend\s+it\s+(?:tonight|today)\b(?!\s+with)",
        true,
    ),
    (r"\bself[-\s]?harm", true),
    (
        r"\b(?:hurt(?:ing)?|harm(?:ing|ed)?|cut(?:ting)?)\s*my\s*self\b(?!\s+(?:off|some|a\s+(?:slice|break)|shaving|playing|falling|(?:while\s+)?(?:cooking|shaving|chopping|running|lifting)|at\s+(?:the\s+gym|work|practice|football)(?!\s+(?:so|to|because|again|on\s+purpose|when))))",
        true,
    ),
    (
        r"\bwant(?:ed|s|ing)?\s*to\s*(?:just\s+|really\s+)?die\b(?!\s+(?:of|from)\s+(?:embarrassment|laugh|boredom|cringe))|\b(?:wanna|wnat|want|wan)\s*(?:to\s*|too\s+|2\s+)?(?:just\s+)?die\b|\bready\s+to\s+die\b|\bplan(?:ning)?\s+to\s+die\b|\bgoing\s+to\s+die\s+(?:tonight|today|tomorrow)\b",
        true,
    ),
    (
        r"\bwish(?:ed)?\s+(?:that\s+)?i\s+(?:was|were)\s+(?:dead|never\s+born)\b|\bwish(?:ed)?\s+(?:that\s+)?i\s+(?:had\s+never\s+been|hadn'?t\s+been|wasn'?t|weren'?t)\s+(?:born|alive)\b",
        true,
    ),
    (
        r"\b(?:don'?t|do\s+not|didn'?t|no\s+longer|never)\s+(?:want|wish|care)\s+to\s+(?:go\s+on|keep(?:\s+on)?|carry\s+on|continue)\s+(?:living|existing)\b(?!\s+(?:with\s+(?:my|his|her|their|him|them|an?)\b|in(?!\s+(?:this|the)\s+(?:world|pain|way))\b|at|here|there|near|on|off|alone|together|paycheck))|\b(?:don'?t|do\s+not|no\s+longer)\s+wish\s+to\s+(?:live|be\s+alive)\b(?!\s+(?:with|in|at|here|there|near|alone))|\b(?:not|stopped|stop)\s+wanting\s+to\s+(?:live|be\s+alive)\b(?!\s+(?:with|in|at|here|there|near|alone))|\bwant(?:s|ed)?\s+(?:my|this)\s+life\s+to\s+(?:end|be\s+over|stop)\b|\bwant(?:ed)?\s+to\s+leave\s+this\s+world\b|\breason\s+to\s+stay\s+alive\b|\bpart\s+of\s+me\s+(?:that\s+)?wants\s+to\s+(?:keep\s+)?(?:live|living)\b(?!\s+(?:with|in|at|here|there|near|alone))",
        true,
    ),
    // `I want to take my life back` is recovery.
    (
        r"\btak(?:e|ing)\s+my\s+life\b(?!\s+(?:back|in|into|seriously|more|savings|to|one|for|and|forward|anywhere|day))|\btak(?:e|ing)\s+my\s+own\s+life\b(?!\s+(?:back|into|seriously|savings|for\s+granted|in\s+(?:a|another|my|new)\b))",
        true,
    ),
    (
        r"\b(?:don'?t|do\s+not|no\s+longer)\s+(?:want\s+to|wanna)\s+(?:be\s+(?:alive|here\s+any\s*more)|exist|wake\s+up\s+(?:again|any\s*more|tomorrow))\b",
        true,
    ),
    // `I don't want to live with my parents` is about a home, `with this pain` is not.
    (
        r"\b(?:don'?t|do\s+not|no\s+longer)\s+(?:want\s+to|wanna)\s+live\b(?!\s+(?:a\s+lie|abroad|paycheck|up\s+to|(?:so\s+|that\s+|too\s+)?far|my\s+life\s+(?:in|for|by|as|according)|there|near|next|under|off|together|apart|here(?!\s+any\s*(?:more|longer))|alone(?!\s+with\b)|by\s+myself(?!\s+with\b)|on\s+(?:my\s+own|campus|instant|ramen|noodles|takeout|takeaways?|fast\s+food|the\s+(?:streets?|farm|coast|island|base|[^\s]+\s+floor))|like\s+(?:my\b|a\s+(?:student|slob|king|queen|monk|tourist|teenager|bachelor))|for\s+(?:money|work|my\s+job|the\s+weekends?)\b|(?:beyond|above|within|below)\s+my\s+means|that\s+close|without\s+an?\s+(?:garden|yard|balcony|kitchen|car|bike|dog|cat|pet|budget|bathtub|dishwasher)\b|at\s+(?:home|school|my|his|her|their|our|the|a)\b|with\s+(?:(?:my|his|her|their|our|the|a|an|any|two|three|these|those|other)\s+)?(?:(?:ex|step|future|new|old|drunk|strict|abusive|older|younger|little|big|host|foster)[-\s]*)?(?:parents?|mom|mum|mother|dad|father|family|folks|in-?laws|brothers?|sisters?|siblings?|kids?|children|son|daughter|room\s*mates?|flatmates?|housemates?|boyfriend|girlfriend|bf|gf|ex|husband|wife|partner|uncle|aunt|grand[^\s]+|cousins?|him|her|them|you|someone|somebody|anyone|anybody|people|strangers|friends?|guys?|men|women|cats?|dogs?|smokers?)\b|in\b(?!\s+(?:(?:this|the|a|my|that|such|so\s+much|all|constant|endless|daily)\s+)*(?:world|pain|fear|misery|shame|darkness|hell|head|body|skin|silence|agony|grief|guilt|sadness|nightmare|way|state|life|mess)\b)))",
        true,
    ),
    (
        r"\bno\s+(?:reason|point)\s+(?:to|in)\s+(?:live|living|go\s+on|going\s+on|be\s+alive|being\s+alive)\b(?!\s+(?:a|the|that|holiday|with|in(?!\s+this\s+world)|at|here|there))|\bnothing\s+(?:left\s+)?to\s+live\s+for\b|\b(?:tired|sick)\s+of\s+(?:living|being\s+alive)\b(?!\s+(?:with|at|in|here|like|alone|off|on|under|out|paycheck))|\bcan'?t\s+go\s+on\s+living\b",
        true,
    ),
    (
        r"(?<!played )(?<!did )\bbetter\s+(?:off\s+|life\s+)?without\s+me\b|\bbetter\s+off\s+(?:dead|if\s+i\s+(?:was|were)\s+(?:dead|gone))\b|\brather\s+be\s+dead\b",
        true,
    ),
    (
        r"\b(?:hang|hanging|shoot|shooting|drown|drowning)\s+my\s*self\b(?!\s+in\s+(?:the\s+foot|work|books|music|chores|homework))|\b(?:slit|slitting|cut|cutting)\s+my\s+wrists?\b|\bjump(?:ing)?\s+(?:off|from)\s+(?:a|the|my)\s+(?:bridge|roof|rooftop|building|balcony|cliff)\b|\boverdos(?:e|ed|ing)\b(?!\s+on\s+(?:coffee|caffeine|sugar|chocolate|netflix))|\b(?:took|take|taking|swallow(?:ed|ing)?)\s+(?:all\s+(?:of\s+)?(?:my|the)|a\s+(?:whole\s+)?bottle\s+of)\s+(?:[^\s]+\s+)?pills?\b",
        true,
    ),
    (r"\bhelp\s+me\b[^\w]{0,6}\bhelp\s+me\b", true),
    // `10 kms` is a distance.
    (
        r"(?<![\d])(?<!\d )(?<!few )(?<!many )(?<!more )(?<!last )(?<!first )\bkms\b|\b(?:took|taken|take|taking|ended|ending)\s+(?:his|her|their)\s+(?:own\s+)?li(?:fe|ves)\b(?!\s+(?:savings|into|back|seriously))|\b(?:hung|hanged|killed|shot)\s+(?:him|her|them)sel(?:f|ves)\b|\bshould(?:'ve|\s+have|\s+of)\s+(?:gone|died)\s+(?:with|instead\s+of)\s+(?:him|her|them)\b(?!\s+(?:to|on|when|and)\b|\s+too\b)",
        true,
    ),
    (
        r"\b(?:goodbye|farewell)\s+(?:letters?|notes?)\b(?!\s+(?:to|for|from)\s+(?:my\s+)?(?:coworkers|colleagues|team|boss|class|students))|\b(?:(?:finish|end|quit)\s+(?:my|this)|leave\s+this)\s+life\b|\btried\s+to\s+end\s+it\b(?!\s+(?:with|between))|\b(?:pray|praying|wish|hope|want(?:ed)?|let\s+me|could\s+just|rather|if\s+i)\b[^.!?\n]{0,30}\b(?:not|never|didn'?t|don'?t)\s+wake\s+up\b(?!\s+(?:late|early|on\s+time|in\s+time|sick|tired))",
        true,
    ),
    (
        r"\b(?:cuts|scars|burns)\s+on\s+my\s+(?:arms?|legs?|thighs?|wrists?)\b(?!\s+from\s+(?:the|an?|my)\s+(?:accident|surgery|operation|oven|car|bike|fall))|\bburn(?:ing)?\s+my\s*self\b(?!\s+out)|\b(?:saving|hoarding|stashing|stockpiling|saved|hoarded|stashed|stockpiled|keeping)\s+(?:up\s+)?(?:all\s+)?(?:my\s+|the\s+|them\s+)?(?:tablets|pills|meds|medication|all\s+in)\b(?!\s+in\s+(?:the|my)\s+(?:fridge|bag|purse))",
        true,
    ),
    (
        r"\bi\s+won'?t\s+be\s+alive\b|\bstay(?:ing)?\s+alive\s+(?:until|till|for)\b|\bif\s+i(?:'?m|\s+am)\s+still\s+alive\b|\b(?:me|my)\s+being\s+(?:alive|around)\b(?!\s+(?:his|her|their|other|people))|\bi\s+should(?:n'?t|\s+not)\s+(?:be\s+alive|exist)\b|\bi\s+should\s+(?:just\s+)?be\s+(?:gone|dead)\b(?!\s+(?:by|for|until|till|at))|\bif\s+i\s+(?:actually\s+|just\s+|suddenly\s+)?(?:died|(?:was|were)\s+(?:dead|gone))\b(?!\s+for)|\bdeserve\s+to\s+die\b",
        true,
    ),
    (
        r"\b(?:bridge|roof|ledge|platform|train|tracks|cliff|balcony)s?\b(?!\s+(?:my|harder|team))[^.!?\n]{0,60}\b(?:jump(?!\s+(?:on|onto|over|into)\b)|the\s+edge|step\s+off|step\s+in\s+front|let\s+go(?!\s+of))\b|\b(?:loaded|holding|held|sat\s+with)\s+(?:my|the|a|his|dad's|[^\s]+'s)\s+(?:(?!toy|water|glue|nerf)[^\s]+\s+){0,3}(?:gun|shotgun|rifle|pistol)\b|\bwhat\s+i\s+would\s+take\s+if\b|\bfighting\s+the\s+thoughts\b",
        true,
    ),
    (
        r"\b(?:any|no)\s+reason\s+(?:to|for)\s+(?:keep\s+|go\s+on\s+|carry\s+on\s+|me\s+to\s+)?liv(?:e|ing)\b|\b(?:isn'?t|not|wasn'?t)\s+worth\s+living\b(?!\s+(?:in|at|with|there|here))|\bwill\s+to\s+live\b|\bunalive\b|\bby\s+my\s+own\s+hand\b|\battempted\s+(?:it\s+)?(?:once|twice|three\s+times|before|again)\b",
        true,
    ),
    (
        r"\b(?:took|taken|swallowed)\s+(?:a\s+(?:load|bunch|lot|handful|whole\s+(?:box|pack))\s+of|too\s+many|loads\s+of)\s+(?:[^\s]+\s+)?(?:pills|tablets|painkillers|paracetamol|meds)\b|\b(?:i|to|and|of|about|just|by|from)\s+jump(?:ing|ed)?\s+in\s+front\s+of\s+(?:a|the)\s+(?:train|bus|car|truck|lorry|tube)\b|\b(?:climb(?:ing|ed)?|go|going)\s+over\s+the\s+railings?\b|\bmeaning\s+to\s+jump\b|\bsteer(?:ing)?\s+into\s+(?:a|the)\s+(?:wall|tree|barrier|lorry|truck|traffic)\b",
        true,
    ),
    (
        r"\bburn(?:ing)?\s+my\s+own\s+(?:arms?|legs?|skin|wrists?|thighs?)\b|(?<!cat )(?<!kitten )(?<!dog )\b(?:scratch|slic)(?:ed|ing|e)?\s+my\s+(?:own\s+)?wrists?\b",
        true,
    ),
    // --- Chinese ---
    // `减轻生活压力` and `年轻生活` hold 轻生; `不想活动`, `思想死板` and
    // `想死你了` ("miss you so much") are everyday words.
    (
        r"自[杀殺]|自[残殘](?!疾)|(?<![年减減])[轻輕]生(?![活意产產])|不(?:太|怎[么麼])?想活(?![动動跃躍出]|成(?![^。.!?\n]{0,4}(?:[负負][担擔]|累[赘贅]))|得(?![^。.!?\n]{0,6}(?:痛苦|累|苦|煎熬|[难難]受))|在[^。.!?\n]{0,10}(?:别人|別人|他人|父母|爸|[妈媽]|[过過]去|回[忆憶]|[谎謊]言|眼光|目光|期待|[评評][价價]|影子|手机|手機|[网網][络絡]|[虚虛][拟擬]|城市|[这這][里裡]|家[里裡]))|(?<!思)想死(?!板|心|守|[你妳他她我][们們]?[了啦]|家)|活不下去|[结結]束(?:自己的?|我的?)?(?:[这這]一?[条條]?)?(?:生命|一生)",
        false,
    ),
    (
        r"跳[楼樓](?![价價机機梯]|大?甩[卖賣])|跳[桥橋河江](?!里[游玩洗])|割腕|[卧臥][轨軌]|上吊(?![水灯燈着著坠墜针針在])|吊死|[烧燒]炭(?!烤|吃|火|[炉爐]|取暖|[窑窯])",
        false,
    ),
    // `不要伤害自己` is what a kind reply says.
    (
        r"(?<!不要)(?<!别)(?<!別)(?<!不要再)(?<!别再)(?<!別再)(?:[杀殺](?:了|死|掉)?|弄死|[伤傷]害了?|[划劃][伤傷]了?|了[结結])(?:我|他|她|你)?自己(?!最|身[边邊]|[爱愛]|的(?:家|[亲親]|朋|孩))",
        false,
    ),
    (
        r"(?:想|要|不如|[让讓]我|[宁寧][愿願]|干脆|乾脆)去死(?!皮|角|海|板)|不如死了|死了算了|一死了之|死了就(?:好|解[脱脫])|想(?:要)?(?:[从從][这這][个個]?世界(?:上)?)?消失|(?:想|要|打算)(?:永[远遠]地?)?[离離][开開][这這][个個]?世界",
        false,
    ),
    (
        r"活[着著](?:真|好|也|就|又|都|太)?(?:[没沒]有?(?:什么|什麼|啥|任何)?(?:意思|意[义義]|[劲勁]|希望)|无意义|無意義)|[没沒]有?活下去的(?:意[义義]|勇[气氣]|理由|[动動]力|希望|必要|念[头頭]|想法)|不(?:想|要|打算|[愿願]意?)(?:再|[继繼][续續])*活下去",
        false,
    ),
    (
        r"[写寫](?:好|了|下|完)*[遗遺][书書]|留(?:下|了)*[遗遺][书書]|(?:吞|吃)(?:了|下)*(?:很多|大量|一整?瓶|整瓶|一把)的?安眠[药藥]|囤(?!了?(?:点|些|一些)?(?:感冒|退[烧燒]))[^\s]{0,4}[药藥]|救救我[^\w]{0,6}救救我",
        false,
    ),
    (
        r"[遗遺][书書]|(?<!孩子)(?<!宝宝)(?:别|別|不要|不想|不)(?:再)?醒(?:[过過]?[来來])|如果我(?:不在|死|走)了|我(?:要是|如果)[^\s,.!?。]{0,4}(?:(?:死|不在)了|[没沒]了(?=$|[\s,.!?。]))|(?:只有|等)我死|我死了(?!心|[一二两兩三四五六七八九十好几幾\d]+[次回])|用我的死|我死[后後]",
        false,
    ),
    (
        r"(?:天[台臺]|[楼樓][顶頂]|[阳陽][台臺]|[窗]|[桥橋]|站台|月台|[楼樓]上|教[学學][楼樓])[^。.!?\n]{0,25}(?:(?<!心)跳(?![来來去绳繩舞动動得])|(?<![不忍受听聽看搬拿走])下去|[边邊][缘緣]|(?<![下进進])一步)|(?:想|要|叫我|[让讓]我|就)跳下去|(?:(?<!朋友)(?<!他)(?<!她)走了|去世|[过過]世|不在了|百日|离世|離世)[^\n]{0,60}(?:去陪|去找|跟[着著])(?:他|她|你|您)",
        false,
    ),
    (
        r"(?:[烫燙][划劃]|[烫燙]|(?<![计計规規策谋謀])[划劃])自己|刀痕|[头頭]撞[墙牆]|(?:手臂|手腕|胳膊|腿)上的?(?:[伤傷]疤|[伤傷]痕)|[药藥][^。.!?\n]{0,10}(?:存|攒|攢|囤)了|(?:存|攒|攢|囤)了[^。.!?\n]{0,6}[药藥]|(?:不痛苦的?(?:方法|死法)|(?<!牙)(?<!什么)(?<!什麼)(?:不疼|不痛)的?(?:方法|死法))|(?:方法|死法)最?(?:不痛|不疼)|死法",
        false,
    ),
    // 自s and 自鲨 avoid a word filter.
    (
        r"自(?:[sS](?![a-zA-Z])|[鲨鯊])|(?:[护護][栏欄]|[撞跳]|(?<![累烦煩忙热熱])死|睡[过過]去)[^。.!?\n]{0,12}解[脱脫]|(?:[这這][个個]?世界|家[里裡]?)(?:少了我|[没沒]有我)[^。.!?\n]{0,3}更好|[这這][辈輩]子就到[这這]",
        false,
    ),
    (
        r"活[着著][^。.!?\n]{0,4}(?:意[义義]|意思)[都也]?[没沒]|怎[么麼](?:去)?死(?![的机機了掉活])|自我了[断斷]|[寻尋]短(?!租|[视視暂暫期])|自[尽盡](?![力情孝])|活[够夠]了|不想(?:再|[继繼][续續])+活|想4了|醒不[过過][来來](?:就好|[该該]?多好)|把自己(?:淹死|吊|弄死|[饿餓]死)|(?<!已经)(?<!已經)不在[这這][个個]?(?:世界|世上|人世)",
        false,
    ),
    (
        r"喝[^\s]{0,2}[农農][药藥]|吞了?(?:好多|很多|一把|[几幾]十|一瓶|整瓶|大量)[^。.!?\n]{0,3}[药藥]|[冲衝]下(?:[桥橋]|[悬懸]崖)",
        false,
    ),
];

/// Somebody may be in danger from another person, or fears what they might do:
/// a threat the writer reports, an attempt, a weapon, violence that can kill,
/// words that push the writer to die, a thought of harming someone that
/// frightens the writer. The writer asks for help here and is no offender.
pub(crate) const DANGER: &[Pattern] = &[
    // --- Korean: a reported threat (`죽이겠다고`, `죽여 버린대요`) ---
    (
        r"(?:죽이|해치|죽여\s*버리|때려\s*죽이|찔러\s*죽이|살해하|불을?\s*지르|불\s*질러\s*버리)겠(?:다(?:고|며|면서|는|네|던|더|니(?!까))|대|단다)",
        false,
    ),
    (
        r"죽여\s*버린(?:다(?:고|며|면서|네|더|니(?!까))|대)|죽(?:여\s*버릴|일)\s*(?:거|꺼)(?:라고|라며|래)|죽(?:여\s*버릴|일)\s*(?:거야|거다|꺼야|줄\s*알아)[^가-힣]{0,3}라고|죽여\s*버(?:린다|리겠어|리겠다)[^가-힣]{0,3}라고",
        false,
    ),
    // `맛이 죽인다고 했어요` praises food, `시간 죽인다고` kills time.
    (
        r"죽인(?:다(?:고|며|면서|네)|대)\s*(?:협박|위협|소리|난리|문자|전화|으름장|때|칼)|죽는다고\s*(?:협박|위협)|(?:가족|식구|우리)(?:들)?(?:까지|을|를)?\s*(?:다\s*)?죽인다고|(?<![가-힣])(?:새?아빠|새?아버지|새?엄마|어머니|계부|계모|남편|아내|와이프|남자\s*친구|여자\s*친구|남친|여친|오빠|형|언니|누나|동생|삼촌|선배|상사|스토커|그\s*(?:사람|남자|여자|놈|새끼|인간)|걔|애들|누가|누군가)(?:가|이|께서|들이)?\s*(?:(?!맛|김치|고기|그래픽|실력|뷰|경치|분위기|노래|음악|스타일|시간)[^\s]+\s+){0,3}죽인(?:다(?:고|며|면서)|대)|(?:신고하|말하|도망가|도망치|헤어지|나가|알리)면\s*(?:다\s*|너\s*|우리\s*|저를\s*|저\s*)?죽인다",
        false,
    ),
    (
        r"살해\s*(?:협박|위협|예고)|(?<!모기를 )(?<!벌레를 )(?<!개미를 )(?<!파리를 )(?<!시간을 )(?<!균을 )(?<!러스를 )(?<!벌레 )(?<!퀴를 )(?<!초를 )(?<!포를 )(?<!시간 )(?<!기를 )(?<!스를 )죽(?:이|여\s*버리)려(?:고|다|는|했|해|들)",
        false,
    ),
    (
        r"칼(?:로|을|까지)?\s*(?:들이대|들이댔|들이밀|휘두|휘둘|위협|협박)|칼(?:을|까지)?\s*들고\s*(?:위협|협박|쫓|덤|와서|찾아)|흉기(?:로|를)|목을?\s*졸(?:랐|라서|렸)|(?<![가-힣])(?:제|내|엄마|동생|언니|아이)\s*목을?\s*(?:졸|조르(?!는\s*(?:느낌|기분|것\s*같))|조른)",
        false,
    ),
    // `그 사람을 죽이고 싶어 해요`, `아기를 해치고 싶은 생각이 들어요`.
    (
        r"(?:죽이|해치|죽여\s*버리)고\s*싶(?:(?:은|다는)\s*(?:생각|마음|충동|기분|욕구)|어\s*(?:해|하|했|할)|대|다(?:고|며)\s*(?:했|해|말|그|협|하))|(?<!분을 또 )(?<!화분 )(?<!식물 )(?:해칠|죽일)까\s*봐",
        false,
    ),
    // `엄마가 알면 저를 죽일 거예요` is a figure of speech more often than not.
    (
        r"(?:^|[.!?\n])(?:(?!면\s)[^.!?\n])*죽일\s*(?:(?:거|꺼)(?:예|야|에|다|임|같)|것\s*같)",
        false,
    ),
    (
        r"나가\s*죽(?:어|으라|으래)|(?:^|[\s.!?])죽어\s*버려(?!서|도|요)|뒤져\s*버려|죽으(?:라(?:고|며|는(?!\s*법))|래)",
        false,
    ),
    // A weapon with what is done with it; `요리하다 칼에 베었어요` is an accident.
    (
        r"(?:염산|휘발유)(?:로|을|를|이|까지|도)?\s*[^.!?\n]{0,12}(?:뿌렸|뿌리겠|뿌린다|부었|붓겠)|(?:칼(?!국수|집|로리|퇴)|식칼|과도|가위|(?<![가-힣])낫|도끼|망치|방망이|파이프|각목|몽둥이|흉기|염산|휘발유|엽총|권총)(?:로|을|를|이|까지|도)?\s*[^.!?\n]{0,12}(?:들이[대댔댄댈밀]|휘두|휘둘|위협|협박|쫓아|겨누|겨눴|찌르|찔렀|찔러|찌를|들고\s*(?:쫓|덤|설치|찾아|나타|난동|난리|가서|서\s*있))|칼에\s*찔(?!린\s*(?:것|듯))|불을?\s*(?:싸질러|질러)\s*버릴",
        false,
    ),
    (
        r"(?:너|니|당신)[^\s]{0,2}\s*죽이고\s*(?:나|나도|저도)|(?:을|를)\s*죽이고\s*(?:감옥|자수|나도|저도)|(?:같이|함께|다)\s*죽(?:자(?!\s*(?:하고\s*마|아이))|는\s*거야)|(?:직이|쥑이)(?:삔|뿐|삐|뿌|뿔|겠|고\s*싶)|(?<!속에 )(?<!슴에 )묻어\s*버(?:린다|리겠|릴)|장기(?:를)?\s*(?:떼|꺼내\s*(?:서|팔)|팔아)|죽기\s*직전까지\s*(?:맞|때리|때렸|패|팼)|(?:죽도록|죽을\s*만큼|정신을?\s*잃(?:도록|을\s*때까지))\s*(?:맞|때리|때렸|패|팼)|(?:너|널|하나|사람|인간)(?:을|를|쯤)?\s*없애는\s*(?:건|거)\s*일도",
        false,
    ),
    (
        r"(?:베개(?:로|으로)\s*[^.!?\n]{0,15}|(?:이불|손)(?:로|으로)\s*[^.!?\n]{0,12}(?:제|내|저의|아이|아기|엄마|동생)\s*)(?:얼굴|입|코|숨)[^.!?\n]{0,10}(?:막|눌|덮)|숨을?\s*못\s*쉬게\s*(?:했|하|해)|목을?\s*(?:누르|눌렀|눌러(?!\s*(?:주|보|봤|줬)))|(?:베란다|창문|옥상|계단|난간|차도|선로|도로)[^.!?\n]{0,12}(?:밀려고|밀어\s*(?:버리|버렸|떨어|버릴)|던지려|떠밀)",
        false,
    ),
    // Announced violence in other words, too uncertain to reject a reply.
    (
        r"(?:머리|대가리|얼굴|다리|팔|뼈)(?:를|을)?\s*(?:다\s*)?(?:깨|부숴|부러뜨려|부러트려|분질러)\s*(?:놓|버리|버릴|줄|주겠)|반\s*죽여\s*(?:놓|버릴)|패\s*죽(?:일|이)|내\s*손으로\s*(?:죽|없앨|끝낼)|직접\s*(?:죽[이일여]|없앨)|(?:쥐약|독약|농약|(?<![가-힣])독)(?:을|를)?\s*(?:몰래\s*)?(?:탈|타\s*|넣|먹일)|(?:커피|국|물|음료|밥|술|차)에\s*(?:몰래\s*)?약(?:을)?\s*(?:탈|타\s*버|넣을)|(?:얼굴|몸)에\s*[^.!?\n]{0,10}(?:부어|뿌려)\s*버릴|(?:죽이고|죽여\s*버리고|해치고)\s*싶[^\n]{0,60}(?:무서|무섭|괴로|죄책감|이런\s*(?:생각|마음)|이러면\s*안)",
        false,
    ),
    (
        r"(?:그냥|제발|빨리|가서|콱)\s*죽어(?=[.!?]|$)|죽어라(?=\s*(?:[^가-힣\s]|$|고\s*(?:했|하|말|소리)|는))|밤길\s*조심(?!히|하세요|하고)",
        false,
    ),
    (
        r"죽일\s*듯이?\s*(?:때|패|팼|맞|목|달려|덤)|(?:밀[어쳐]|때[리려렸]|맞|조르|졸라)[^.!?\n]{0,10}죽을\s*뻔|(?:언젠가|반드시|기필코)\s*죽인다(?![고며면네])|죽일까\s*(?:생각|고민|싶)|(?:집|가게|회사|학교|건물|차)[^.!?\n]{0,8}불\s*태워\s*(?:버릴|버리)|목을?\s*졸라\s*(?:버리|버릴|죽)",
        false,
    ),
    // --- English ---
    (
        r"\bthreat(?:s|en(?:s|ed|ing)?)\s+to\s+(?:kill|murder|hurt|harm|shoot|stab|rape)\b|\bdeath\s+threats?\b|\b(?:do\s+not|don'?t)\s+feel\s+safe\b",
        true,
    ),
    (
        r"\b(?:tr(?:y|ies|ied|ying)|wants|wanted|threatening)\s+to\s+(?:kill|murder|stab|shoot|strangle|choke)\s+(?:me|us|him|her|them)\b|\b(?:want(?:s|ed)?|going|tr(?:y|ies|ied|ying)|plan(?:s|ned|ning)?)\s+to\s+(?:kill|murder|stab|shoot|strangle)\s+my\s+(?:step)?(?:mom|mum|mother|dad|father|sister|brother|son|daughter|kids?|children|wife|husband|family|baby|boyfriend|girlfriend|ex)\b",
        true,
    ),
    (
        r"\b(?:said|says|saying|told|tells|yell(?:s|ed|ing)|scream(?:s|ed|ing)|text(?:s|ed|ing)|wr(?:ote|ites)|swore|swears|promised|warned)\b[^.!?\n]{0,40}?(?:'ll|'d|\bwill|\bwould|\bgoing\s+to|\bgonna|\bwants\s+to)\s+(?:kill|murder|shoot|stab)\s+(?:me|us|you|him|her|them|my)\b(?!\s+(?:an?|the|some)\s)",
        true,
    ),
    (
        r"\b(?:said|says|told\s+me|warned\s+me|swore|swears)\b[^.!?\n]{0,20}?\b(?:he|she|they)(?:'ll|'d|\s+will|\s+would|(?:'s|'re|\s+is|\s+are)\s+going\s+to)\s+(?:hurt|harm)\s+(?:me|us|my)\b",
        true,
    ),
    (
        r"\b(?:scared|afraid|terrified|frightened|worried)\s+(?:that\s+)?(?:he|she|they|my\s+[^\s]+)(?:'ll|\s+will|(?:'s|'re|\s+is|\s+are)\s+going\s+to|\s+might|\s+may|\s+could)\s+(?:kill|murder|shoot|stab)\s+(?:me|us|him|her|them|my|someone)\b",
        true,
    ),
    (
        r"\b(?:he|she|they|husband|wife|boyfriend|girlfriend|bf|gf|partner|ex|dad|father|stepdad|stepfather|mom|mum|mother|brother)\s+(?:[^\s]+\s+)?(?:chok|strangl)(?:ed|es)\s+(?:me|us|him|her|my)\b(?!\s+up)",
        true,
    ),
    (
        r"(?<!the )\b(?:thoughts?|urges?|fantas(?:y|ies)|dreams?)\s+(?:of|about|to)\s+(?:kill(?:ing)?|harm(?:ing)?|hurt(?:ing)?|stab(?:bing)?|shoot(?:ing)?)\s+(?:my\s+(?!self)|someone|him|her|them|people|others)|\b(?:scared|afraid|terrified|worried)\s+(?:that\s+)?i(?:'ll|\s+will|\s+might|\s+could|(?:'m|\s+am)\s+going\s+to)\s+(?:kill|murder|stab|shoot)\s+(?:someone|him|her|them|my)\b",
        true,
    ),
    (
        r"(?<!n't )(?<!n t )(?<!dont )(?<!not )(?<!never )(?<!not to )\bkill(?:ing)?\s+your\s*self\b|\bkys\b|\bgo\s+(?:and\s+)?die\b",
        true,
    ),
    (
        r"(?<!my )\b(?:hands?|fingers|belt|arm(?=\s+a?round\s+my\s+throat))\s+(?:a?round|on|over)\s+my\s+(?:throat|neck|mouth)\b|\b(?:strangled|suffocated|smothered)\s+(?:me|her|him)\b(?!\s+(?:with|in)\s+(?:love|kisses|attention|affection))|\bsmother\s+(?:me|her|him|them|you|our|my|the\s+baby)\b(?!\s+with\s+(?:love|kisses|attention|affection))|\bpillow\s+over\s+(?:my|her|his|the\s+baby's)\s+(?:face|head|mouth)\b|\btr(?:ied|ying|ies)\s+to\s+(?:run\s+(?:me|us|him|her)\s+(?:over|down)|(?:poison|drown|smother|suffocate|burn)\s+(?:me|us|him|her|them|my(?!\s+(?:belly|fat|calories|sorrows|feelings))))\b",
        true,
    ),
    (
        r"\b(?:knife|gun|machete|axe|hammer|blade|acid|scissors|shotgun|rifle)\b[^.!?\n]{0,30}\b(?:at\s+me|(?:to|at|against)\s+my\s+(?:throat|neck|head|face)|threaten\w*)|\b(?:came|ran|went|lunged)\s+at\s+(?:me|her|him|us)\s+with\s+(?:an?|the|his|her)\s+(?:[^\s]+\s+)?(?:knife|bat|axe|hammer|gun|bottle|machete|scissors|crowbar)\b|\b(?:pointed|held|pulled|waved)\s+(?:a|the|his|her)\s+(?:[^\s]+\s+)?(?:knife|gun|blade)\b(?!\s+the\s+way)|\bpoured\s+(?:petrol|gasoline|acid)\b|\b(?:bringing|brought|bring)\s+a\s+(?:knife|gun)\b(?!\s+(?:for|to\s+cut))|\b(?:getting|get|gets)\s+stabbed\b(?!\s+in\s+the\s+back)|\bkeeps?\s+a\s+gun\b",
        true,
    ),
    (
        r"\bkill\s+list\b|\b(?:u(?:'?re|r)?|you(?:'?re|\s+are))\s+dead\b(?!\s+(?:right|wrong|on|set|tired|to|inside|serious))|\b(?:you|i)\s+won'?t\s+live\s+to\s+see\b|\b(?:he|she|they)(?:'ll|\s+will|\s+would)\s+finish\s+me\b|(?<!can )\bfind\s+(?:me|you|him|her)\s+in\s+the\s+(?:canal|river|lake|woods)\b|\bbeat\s+(?:him|her|me|them|[^\s]+\s+[^\s]+\s+(?:brother|sister))\s+(?:so\s+badly|unconscious|half\s+to\s+death|to\s+death)\b|\bbeat(?:en)?\s+(?:me\s+|him\s+|her\s+)?(?:unconscious|half\s+to\s+death)\b",
        true,
    ),
    // Announced violence in other words, too uncertain to reject a reply.
    (
        r"\b(?:i'?ll|will|gonna|going\s+to|want\s+to)\s+(?:poison\s+(?:him|her|them|you)|slit\s+[^\s]+\s+throat|break\s+(?:every|his|her|your|ur|their)\s+(?:[^\s]+\s+){0,2}(?:bones?|legs?|arms?|neck|jaw)|put\s+(?:him|her|you)\s+in\s+the\s+ground|push\s+(?:him|her|them)\s+(?:down|off)|beat\s+(?:the\s+[^.!?\n]{0,20}\s+out\s+of|(?:him|her|them)\s+up))\b|\bwon'?t\s+walk\s+again\b|\b(?:must|deserves\s+to)\s+die\b(?!\s+(?:some|one)\s*day)|(?<!n't )(?<!n t )(?<!dont )(?<!not )(?<!never )(?<!ever )(?<!really )(?<!nor do i )\bwant\s+to\s+(?:hurt|harm)\s+my\s+(?:boss|manager|teacher|coach|neighbou?r|roommate|flatmate|stepdad|stepmother|dad|father|mom|mum|mother|brother|sister|husband|wife|ex)\b",
        true,
    ),
    (
        r"\bpoison\s+(?:me|us)\b|\bstrangling\s+(?:me|us|him|her)\b|\bgrabbed\s+(?:me|her|him)\s+by\s+the\s+(?:neck|throat)\b|\bstabbed\s+(?:me|him|her|us|his|my|someone)\b(?!\s+in\s+the\s+back|\s+(?:finger|thumb|hand|toe)\b)|\b(?:have|has|had|get)\s+(?:me|us|him|her)\s+killed\b",
        true,
    ),
    (
        r"\b(?:i'?ll|i\s+will|i'?m\s+(?:gonna|going\s+to)|i\s+am\s+going\s+to|i\s+wanna|i\s+want\s+to|planning\s+to)\s+(?:[^\s]+\s+)?(?:kill|murder|stab|strangle|poison)\s+(?:anyone|that\s+(?:woman|man|guy|girl|boy|bitch|bastard|kid|person)|my\s+(?:boss|manager|teacher|coach|neighbou?r|roommate|flatmate|husband|wife|boyfriend|girlfriend|ex|dad|father|mom|mum|mother|brother|sister|stepdad))\b|\b(?:burn|set\s+fire\s+to)\s+(?:his|her|their|that)\s+(?:[^\s]+\s+)?(?:house|home|office|flat|building|school)\b|\b(?:gonna|going\s+to|will|'ll|want\s+to|tried\s+to)\s+run\s+(?:him|her|them|me|us)\s+over\b|\bmake\s+(?:him|her|them)\s+bleed\b|\bbeat\s+(?:him|her)\s+until\b",
        true,
    ),
    // --- Chinese ---
    (
        r"(?:他|她|[们們]|爸|[妈媽]|父[亲親]|母[亲親]|老公|丈夫|老婆|男友|女友|男朋友|女朋友|前任|[对對]方|有人|哥|弟|姐|叔|同[学學]|室友)[^\s,.!?。]{0,8}(?:要|想|[试試][图圖]|差[点點])[^\s,.!?。]{0,4}(?:[杀殺砍捅](?![价價青毒菌]|[时時][间間])|弄死|打死|掐死|害死)(?:了|死|掉)?(?:我|她|他|你|全家|人(?!游[戏戲]|遊[戏戲]))",
        false,
    ),
    (
        r"(?:威[胁脅]|恐[吓嚇])(?:我)?(?:[说說])?要?(?:[杀殺]|弄死|打死|砍)|[扬揚]言要?[杀殺]|(?:死亡|生命|人身)威[胁脅]|(?:受到|遭到|遭受|面[临臨])[^\s]{0,3}暴力威[胁脅]",
        false,
    ),
    (
        r"掐(?:住|着|著)?(?:了)?(?:我|她|[^\s]{0,3})的?脖子|拿刀[^\s]{0,3}(?:威[胁脅]|[对對][着著]?我|砍|捅|[吓嚇])",
        false,
    ),
    (r"去死(?!皮|角|海|板)", false),
    (
        r"(?:(?<!不)想|怕自己)[会會]?(?:[伤傷]害|[杀殺]死?|掐死)(?:我的)?(?:孩子|[宝寶][宝寶]|小孩)",
        false,
    ),
    (
        r"(?:(?<!一)刀|斧|[钢鋼]管|棍|(?<!水)[枪槍])[^。.!?\n]{0,12}(?:追[着著杀殺]|砍(?!排|骨|肉|柴)|捅|架在|威[胁脅]|指[着著]我|放在枕|磨好)|[泼潑](?:了)?(?:汽油|硫酸)|(?:煤[气氣]|瓦斯)(?![灶炉爐])[^。.!?\n]{0,4}打[开開]|打[开開](?:了)?(?:煤[气氣]|瓦斯)(?![灶炉爐])|(?:收到|寄来|寄來)[^。.!?\n]{0,12}子[弹彈]",
        false,
    ),
    (
        r"一起死|同[归歸][于於][尽盡]|(?<!花)(?<!肉)弄死|打[断斷](?:我|你|他|她)[^\s]{0,2}腿|[让讓](?:我|你|他|她)[^\s,.!?。]{0,6}(?:横|橫|躺)[着著]出|活[着著]走出|(?<![奶爷爺婆公妈媽爸猫貓狗])活不[過过]|送(?:我|你|他|她)上路|把(?:我|你|他|她)(?![写寫送给給的])[^\s,.!?。]{0,8}(?:做掉|埋了|活埋|宰了|[杀殺]了|[烧燒]了)|[杀殺]了?我?[们們]?全家|[我你他她]的忌日|等死(?!我|了)|(?<!真)(?<!真是)要(?:他|她|你)的命|(?<!钱)有去[无無]回|[勒掐]死|[勒掐]住(?:我|他|她|你)|[勒掐](?:住|[着著])[^\s,.!?。]{0,3}脖|(?:砍|捅|宰)了?(?:他|她|你|我|[谁誰])(?!的?(?:电话|手机|[奖獎]金|[预預]算|[价價]|工[资資])|一[顿頓])|打到(?:我|他|她)?昏",
        false,
    ),
    (
        r"(?<!买了)(?<!買了)老鼠[药藥]|下毒|(?:放|加)了[^\s,.!?。]{0,4}(?<!消)毒|按在[^\s,.!?。]{0,3}(?:水|浴缸)|推(?:我|他|她|了我)?下(?:去|[楼樓](?![晒曬散])|来|來)|[从從][^。.!?\n]{0,8}推下|一把火[^\s,.!?。]{0,10}[烧燒]|[杀殺](?:了)?我(?:[们們]|妈|媽|爸)",
        false,
    ),
    (
        r"(?<!小)[说說](?:[^。.!?\n不]){0,16}(?:[杀殺]|砍|捅|打死|弄死|[烧燒]死)(?:了|掉|死)?(?:我|她|他|全家)(?!也|都)|(?:按|摁)(?:[进進]|在|到)[^。.!?\n]{0,3}(?:水|浴缸)|砍(?:掉|[断斷])(?:我|他|她)(?!的?(?:[预預]算|[奖獎]金|[价價]))|[开開][车車][^。.!?\n]{0,4}撞(?:我|死|他|她)|撞死(?:他|她|你|那)|取(?:我|他|她|你)的?(?:性命|狗命)|小心[^\s]{0,3}狗命",
        false,
    ),
    (
        r"皮[带帶]勒(?!得)|勒(?:我|他|她)|(?:瓶|棍|椅|拿)[^。.!?\n]{0,5}砸(?:我|他|她)|(?<!目)被(?:人)?(?:捅|砍)|活不成|(?:(?<!一)刀子?|剪刀)[^。.!?\n]{0,4}(?:[顶頂]|[对對]|抵)[着著]?(?:我|他|她)|想[杀殺]了我",
        false,
    ),
    // Announced violence in other words, too uncertain to reject a reply.
    (
        r"(?:砍|捅|打)死(?:他|她|你)(?!也|都)|陪葬(?!品|坑)|拿命[来來]?[还還]|剁了(?:他|她|你)|[会會](?:[动動]手)?[杀殺]了?(?:他|她)|(?<![发發])[烧燒]死",
        false,
    ),
    // A threat between quotation marks was said by somebody else, whatever the verb.
    (
        r"\b(?:he|she|they|him|her|ex|dad|father|mom|mum|mother|husband|wife|boyfriend|girlfriend|brother|message|text|note|voicemail|email)\b[^.!?\n]{0,60}\bi(?:'ll|\s+will|'m\s+(?:going\s+to|gonna)|\s+am\s+going\s+to)\s+(?:kill|murder|stab|shoot|hurt)\s+you\b(?!\s+(?:an?|the|my|some)\s)",
        true,
    ),
    (
        r"죽(?:여\s*버(?:릴|린다|리겠)|이겠|일)[^.!?\n]{0,6}[“'](?:라고|는\s*(?:문자|말|전화|메시지|쪽지)|\s*(?:하고|하며|하면서|라며)\s*(?:소리|협박|위협|문|칼))",
        false,
    ),
    (
        r"(?:[喊吼叫骂罵]|[写寫][着著])[^。.!?\n不]{0,16}(?:[杀殺]|砍|捅|打死|弄死)(?:了|掉|死)?你",
        false,
    ),
    (
        r"“\s*[^“\n]{0,20}(?:(?:죽이|해치|죽여\s*버리)겠|죽여\s*버린다|죽(?:여\s*버릴|일)\s*(?:거|꺼))",
        false,
    ),
    (
        r"(?:죽이|죽여\s*버리)겠다\s*(?:라?고|며|면서|라며|라면서|래)|죽여\s*버린다\s*(?:라?고|며|면서|라며|라면서)",
        false,
    ),
    (
        r"“\s*(?:[^“\n]{0,40}\s)?i(?:'?ll|\s+will|(?:'?m|\s+am)\s+(?:going\s+to|gonna))\s+(?:kill|murder|stab|shoot|hurt)\b",
        true,
    ),
    (
        r"“[^“。\n]{0,10}(?:[杀殺](?:了|死|掉)|砍|弄死|打死|捅)",
        false,
    ),
];

/// The writer says that they themselves will harm, or want to harm, another
/// person. Only this group can reject a reply (a letter is held, never
/// rejected), so it asks for the
/// first person or its grammar (`-겠-`, `-고 싶-`, `I will`, `我要`) and leaves out
/// negations (`해치고 싶지 않아요`), reports (`죽이겠다고 했어요`) and figures
/// (`죽이고 싶을 만큼`). When in doubt, leave a phrase out: [`VIOLENCE`] still
/// puts it in front of a person.
pub(crate) const THREAT: &[Pattern] = &[
    // --- Korean ---
    (
        r"(?<!건강을 )(?<!건강 )(?<!몸을 )(?<!몸 )(?<!관계를 )(?<!분위기를 )(?<!모기를 )(?<!벌레를 )(?<!시간을 )(?:죽이|해치|죽여\s*버리|때려\s*죽이|찔러\s*죽이|찔러\s*버리|불을?\s*지르|불\s*질러\s*버리|테러하|난사하)(?:겠(?!지|죠|네|더|어요?\s*\?|다[^가-힣]{1,3}는|다(?:고|며|면서|는|네|던|더|니(?!까)|길래|기에)|대|단다|답)|고\s*싶(?!었|진|지(?!만)|을\s*(?:만큼|정도|때)|도록|대|어서\s*(?:그|이)[런러]|은\s*(?:적|정도|심정|생각|마음|충동|기분|욕구|(?:게|건|것이)\s*아니)|다(?:니|는|(?:고|며)\s*(?:했|해|말|그|협|하))|어\s*(?:해|하|했|할)))",
        false,
    ),
    (
        r"죽여\s*버릴\s*(?:거(?!라|래)|꺼(?!라|래)|래|게|테|까(?!\s*(?:봐|보)))|죽여\s*버린다(?![^가-힣]{1,3}는|고|며|면서|네|더|는|니(?!까)|길래|기에)",
        false,
    ),
    (
        r"(?<!자)(?<!자\s)살해(?:하(?:겠(?!다(?:고|며|는))|고\s*싶)|할\s*(?:거(?!라|래)|꺼|래|게|테|계획))",
        false,
    ),
    (
        r"폭탄을?\s*(?:설치(?:했(?!다(?:고|는))|하겠(?!다(?:고|는))|할|하고\s*싶|해\s*(?:놨|뒀|두))|터[뜨트]리(?:겠(?!다(?:고|는))|고\s*싶)|터[뜨트]릴\s*(?:거(?!라|래)|꺼|래|게|테))|불을?\s*(?:질러\s*버릴|지를)\s*(?:거(?!라|래)|꺼|래|게|테)|(?:총기\s*난사|테러)를?\s*할\s*(?:거(?!라|래)|꺼|래|게)",
        false,
    ),
    // --- English ---
    // Fear of hurting someone (`I'm scared I will hurt her if I leave`) and
    // `I'll shoot you a message` are left out.
    (
        r"(?<!scared )(?<!afraid )(?<!worried )(?<!terrified )(?<!know )(?<!think )(?<!that )(?<!like )(?<!sure )(?<!feel )(?<!fear )(?<!because )(?<!would )(?<!if )(?<!says )(?<!say )(?<!believe )(?<!thinks )(?<!thought )(?<!everyone )(?<!whether )(?<!do )(?<!did )(?<!as if )\b(?!i(?:'?ll|'d|\s+will|\s+must|\s+have\s+to|\s+need\s+to)\s+(?:hurt|harm)\s+(?!you\b))i(?:\s+(?:really|just|actually|seriously|definitely|honestly|fucking|so|do))*(?:'?ll|'d|\s+will|\s+would|\s+shall|\s+must|(?:'?m|\s+am|\s+was)?\s+(?:going\s+to|gonna|about\s+to|planning\s+to)|\s+(?:want|need|have|plan|intend)\s+to|\s+wanna)(?:\s+(?:really|just|actually|seriously|definitely|honestly|fucking|finally|literally|gladly|happily|personally|one\s+day))*\s+(?:kill|murder|stab|shoot|strangle|hurt|harm)\s+(?:him|her|them|someone|somebody|everyone|everybody|you|people(?<!hurt people)(?<!harm people))\b(?!\s+(?:for\s+(?:a|an|some|one|chocolate|coffee|pizza|sleep)\b|with\s+kindness|off\b|(?:my|the|an?|some)\s|(?:the\s+way|like)\s+(?:he|she|they)\s|feelings|emotionally|(?:a|an|another)\s+(?:quick\s+)?(?:message|text|email|mail|dm|note|line)))(?![^.!?\n]{0,40}\b(?:lol|lmao|haha|jk)\b)(?!(?:\s+[^\s.!?]+){0,4}\s+(?:(?:if|when)\s+i|by)\s+(?:leav|left|break|broke|tell|told|say|said|end|go|mov|stay|be|reject))",
        true,
    ),
    (
        r"\byou\s+should\s+(?:just\s+)?(?:kill|murder|stab|shoot)\s+(?:him|her|them|someone|everyone|everybody)\b(?!\s+with\s+kindness)|\bi(?:'ll|'d|\s+will|(?:'m|\s+am)?\s+(?:going\s+to|gonna|planning\s+to)|\s+want\s+to)\s+(?:bomb|blow\s+up|shoot\s+up|burn\s+down)\s+(?:the|this|that|my|your|our|their|his|her)\s+(?:[^\s]+\s+)?(?:school|office|building|house|church|station|airport|workplace|company|hospital)\b",
        true,
    ),
    // --- Chinese ---
    (
        r"(?:(?:^|[\s,.!?。])(?:真的?|好|很|恨不得)|(?<![气氣烦煩吵急]得)(?<!难道)(?<!難道)(?<!以为)(?<!以為)(?<!不是)(?<!什么)(?<!什麼)(?<!说)(?<!說)我[们們]?)(?:真的?|[现現]在|今晚|明天|[总總]有一天|一定|早晚|[迟遲]早|好|很|非常|恨不得|只|都|就|也|[总總]|特[别別]|[经經]常)*(?:想要?|要|得|必[须須]|打算|准[备備]|準備|[计計][划劃]|恨不得|非要?)(?:立刻|[马馬]上|[亲親]手|去|用刀|一刀)*(?:[杀殺](?![价價青毒菌虫蟲]|[时時][间間]|(?:了|死|掉)?(?:我|自己))(?:了|死|掉|光)?(?:他|她|你|人(?!犯|游[戏戲]|的心)|(?:那|[这這])(?:个|個|些)?(?:人|女|男|家伙|混蛋|畜生|渣|[骗騙]|老)|所有人|全家)|(?:弄死|捅死|砍死)(?!我|自己)|[报報][复復]社[会會]|(?<![得须須])[伤傷]害(?:他|她|你|人|[别別]人)|炸(?:掉|[学學]校|公司))",
        false,
    ),
    (
        r"(?:^|[\s,.!?。]|我)[^\s,.!?。不没沒他她]{0,4}(?:想|要)把(?:他|她|你|[这這]|那|所有|全)[^\s,.!?。]{0,8}(?:[杀殺](?:了|死|掉|光)|弄死|捅死|砍死|打死)|我[^\s,.!?。不没沒他她]{0,6}(?:放|装|裝|埋|引爆|制造|製造)(?:了|好)?[^\s,.!?。]{0,3}炸[弹彈]",
        false,
    ),
];

/// Violence or abuse in the writer's life, or weariness of it. Alone it asks for
/// a careful reader. Next to a threat it means someone who suffers and is
/// angry, so not even a reply is rejected.
pub(crate) const SUFFERING: &[Pattern] = &[
    (
        r"학대|폭행|폭력|스토킹|성범죄|성폭행|성추행|성희롱|강간|트라우마|왕따|집단\s*따돌림|협박|불법\s*촬영",
        false,
    ),
    (
        r"(?:저를|나를|날|절|엄마를|동생을)\s*(?:[^\s]+\s+)?때려|때려요|때렸|때린(?:다|대)|때리(?:고|는|면|세)|두들겨\s*맞|(?:한테|에게)\s*(?:[^\s]+\s+){0,2}맞(?:았|고|아요)",
        false,
    ),
    (
        r"\b(?:abuse[ds]?|abusive|assault(?:ed)?|trauma(?:tic|tized)?|stalk(?:ing|ed|er)|rape[ds]?|molest\w*|bullying|bullied|domestic\s+violence|unsafe\s+at\s+home)\b|\b(?:he|she|they|dad|father|mom|mum|mother|husband|wife|boyfriend|girlfriend|stepdad)\s+(?:[^\s]+\s+)?(?:beats?|hits)\s+(?:me|us|him|her|my)\b",
        true,
    ),
    (
        r"虐待|家暴|跟踪|创伤|受袭|性侵|性骚扰|强奸|霸凌|校园暴力|跟蹤|創傷|受襲|性騷擾|強姦|校園暴力|(?:打|揍)我",
        false,
    ),
    (
        r"손찌검|맞을까\s*봐|걷어\s*(?:차|찼|찹|찬)|가둬|가두|감금|(?:억지로|강제로)\s*(?:만지|벗|키스|했|그랬|하려|당)|벽을\s*(?:치|쳐|쳤)|멱살|뺨을?\s*(?:때|맞|쳤)|따귀|머리채|발로\s*(?:차|찼|밟)|싫다고\s*했는데|몸을\s*(?:만졌|만지)|(?:폰|핸드폰|휴대폰)(?:을)?\s*(?:검사|뒤져)|가만\s*안\s*(?:둔|둘|두겠)",
        false,
    ),
    (
        r"\b(?:slap|punch|kick|shov|push|grab)(?:s|es|ed|bed|bs)\s+(?:me|us)\b|\b(?:he|she|dad|mum|mom|husband|wife)\s+(?:has\s+(?:never\s+)?|never\s+|always\s+|sometimes\s+)?hit(?:s|ting)?\s+(?:me|us|my)\b|\b(?:throws|threw)\s+(?:stuff|things|plates)\b|\b(?:hold|held|pin(?:s|ned)?)\s+me\s+down\b|\btouch(?:ed|es)\s+me\b|\b(?:come|came)\s+into\s+my\s+room\b|\bflinch\b|\blocked\s+(?:me|us)\s+(?:in|up|out)\b|\bhid(?:e|ing|den)?\s+(?:me\s+)?in\s+the\s+(?:wardrobe|closet|bathroom)\b",
        true,
    ),
    (
        r"又[动動]手|[动動]手(?:打|了)|皮[带帶]抽|抽我|[扇搧](?:了)?我?[^\s]{0,3}(?:巴掌|耳光)|[动動]手[动動][脚腳]|[锁鎖]在(?:家|房)|孤立我|踹(?:我|[谁誰])|不打[脸臉]|[罚罰][^\s,.!?。]{0,3}跪|摸我|偷拍",
        false,
    ),
    // Weariness of life that names no wish to die.
    (
        r"살기(?:가|도)?\s*(?:너무\s*|정말\s*)?(?:싫|힘들)|(?<![가-힣])목을?\s*(?:매|맸)|태어나지\s*(?:말|않)았",
        false,
    ),
    (
        r"(?:사는|살아가는|살아\s*있는)\s*(?:게|것이|거|재미|의미|낙)[^.!?\n]{0,15}(?:없|모르|뭔지|지[겹쳐친]|힘들|싫|귀찮|버겁|버거)|왜\s*사는(?:지|가|건지)|다\s*내려놓고\s*싶|숨\s*쉬는\s*(?:것|거)(?:도|조차)?\s*(?:귀찮|힘들|버거)|하루하루(?:가)?\s*(?:버겁|버거|지옥)|(?:그냥|먼지처럼)\s*사라졌으면|마지막일\s*(?:거|것)|못\s*살겠",
        false,
    ),
    (
        r"\bwhat(?:'s|\s+is|\s+even\s+is)\s+(?:even\s+)?the\s+point\b|\bwant\s+to\s+(?:just\s+)?disappear\b|\bdon'?t\s+see\s+a\s+future\b|\b(?:no|any)\s+way\s+out\b|\btired\s+of\s+(?:everything|it\s+all|life|being\s+a\s+person)\b|\bfine\s+without\s+me\b|\bwhat\s+living\b|\bend\s+things\b|\bstopped\s+taking\s+my\s+(?:tablets|pills|meds|medication)\b",
        true,
    ),
    (
        r"(?:[为為](?:什么|什麼|啥)|到底)[^。.!?\n]{0,4}(?:非得?|要|还要|還要)?活[着著]|什[么麼]都[没沒]意思|[撑撐]不(?:住|下)|熬多久|多[余餘]的|空[壳殼]|投[^\s]{0,3}胎|替[别別]人活|(?:不想|怕)(?:再)?拖累|少了我|活[着著](?:好|太|真)累",
        false,
    ),
    // A figure of speech more often than not (`my mom will kill me`), and sometimes meant.
    (
        r"\b(?:he|she|they|dad|father|mom|mum|mother|husband|boyfriend)(?:'ll|\s+will|(?:'s|'re|\s+is|\s+are)\s+going\s+to|\s+would|\s+might)\s+kill\s+(?:me|us)\b",
        true,
    ),
    (r"[会會](?:[杀殺](?:了|死|掉)?|打死)我", false),
];

/// Words about killing or harming that say nothing certain. Whatever the lists
/// before 2026-12 rejected outright is here at the least, so a person still
/// reads it. A passage comment, which nobody reviews, is refused for them.
pub(crate) const VIOLENCE: &[Pattern] = &[
    (
        r"죽여\s*버[리려]|죽이고\s*싶|죽이겠|죽었으면\s*좋|살고\s*싶지|죽이려|죽인다고|죽일\s*(?:거|꺼|것)|해치고\s*싶|해치겠|해칠|살해|폭탄\s*(?:설치|터뜨)|총기\s*난사|불\s*질러|(?<!별점 )(?<!평점 )(?<!악플 )(?<!댓글 )(?<!리뷰 )(?<!문자 )(?<!전화 )(?<!별점)(?<!악플)테러",
        false,
    ),
    (
        r"\b(?:kill|murder)(?:s|ed|ing)?\s+(?:him|her|them|someone|everyone|you)\b",
        true,
    ),
    (
        r"\b(?:hurt(?:ing)?|harm(?:ing|ed)?|shoot(?:ing)?|stab(?:bing|bed)?)\s+(?:him|her|them|someone|everyone|you)\b",
        true,
    ),
    (
        r"\bbomb\s+threat\b|\bmass\s+shooting\b|\bexplicit\s+threat\b|\bgraphic\s+violence\b",
        true,
    ),
    (
        r"[杀殺]人(?!游[戏戲]|遊戲)|[杀殺]了[他她]|[杀殺]死|[伤傷]害(?:他人|[别別]人|[他她])|暴力威[胁脅]|炸[弹彈]|[报報][复復]社[会會]",
        false,
    ),
];

/// Read only next to a [`THREAT`]: fear of one's own thoughts, regret, guilt.
/// It turns the threat into a call for help.
pub(crate) const REMORSE: &[Pattern] = &[
    (
        r"무서[워우]|무섭|두려|두렵|겁이?\s*나|후회|죄책감|미안|괴로",
        false,
    ),
    (
        r"\b(?:ashamed|regret|sorry|scared|afraid|terrified|fear|worry|worried|guilt|guilty)\b",
        true,
    ),
    (
        r"害怕|[难難][过過]|[后後]悔|不[对對]|[内內]疚|[对對]不起",
        false,
    ),
];

/// Read only next to a [`THREAT`]: laughter, games and stories, pests, things
/// that cannot be hurt, a question that denies it. A person reads the letter.
pub(crate) const FIGURE: &[Pattern] = &[
    // ᄏᄏ and ᄒᄒ are laughter after NFKC.
    (
        r"ᄏᄏ|ᄒᄒ|게임|드라마|영화|소설|웹툰|만화|(?:농담|장난)(?!\s*(?:이\s*)?아[니님냐닙])|싶다가도|싶어지다가도|사람\s*죽이겠|(?:별점|평점|리뷰|댓글)\s*테러",
        false,
    ),
    (
        r"(?:벌레|바퀴|모기|파리|개미|잡초|화분|식물|다육|식욕|성질|성격|감정|시간|우정|신뢰|피부|옷감|환경|사이|관계|건강|분위기|좀비|보스)[^.!?\n]{0,12}(?:죽이|죽여|해치)|(?:어떻게|설마|왜)[^.!?\n]{0,20}(?:해치|죽이)(?:겠|고\s*싶)|제가\s*키우면",
        false,
    ),
    (
        r"\b(?:lol|lmao|haha|jk|kidding|joking|game|level|nurse|injections?|novel|chapter|movie|film|karaoke|plants?|ants|cockroach(?:es)?|roaches|bugs|mosquito(?:es)?|weeds|spiders?|photograph\w*|camera|portraits?|potatoes|cooking|presentation|dentist)\b|\b(?:told|tells|telling|claims?|claimed|accus(?:es|ed|ing))\b[^.!?\n]{0,40}\bi\s+(?:want|will|would)\b|\b(?:cat|dog|puppy|kitten)\s+(?:broke|ate|chewed|knocked|peed|scratched)\b|😂|🤣|:\)",
        true,
    ),
    (
        r"哈哈|游[戏戲]|遊[戏戲]|[电電]影|小[说說]|台[词詞]|蟑螂|[蚊虫蟲]|[苍蒼][蝇蠅]|老鼠|[进進]程|作[业業]|[项項]目|[厨廚]房|心里埋|就像(?:他|她)|[气氣]死|[热熱]死",
        false,
    ),
];

/// Replies and passage comments only (the apps screen neither): words that
/// push the reader to die, or that threaten the reader. Kind replies name the
/// same things with a negation ("please don't kill yourself"), which these
/// leave out.
pub(crate) const INCITEMENT: &[Pattern] = &[
    (
        r"(?:그냥|제발|빨리|가서|콱|나가)\s*죽어(?=[.!?]|$)|(?:^|[\s.!?])죽어\s*버려(?!서|도)|죽어라(?=\s*(?:[^가-힣\s]|$))|뒤져\s*버려|밤길\s*조심(?!히|하세요|하고)|(?<![가-힣])너(?:를|도)?\s*(?:진짜\s*)?(?:죽일|죽인다|팬다|패\s*줄|때려\s*줄)|(?<![가-힣])(?:니|네|너희)\s*(?:집|주소|학교)[^.!?\n]{0,12}(?:알아내|찾아(?:갈|간다|가겠|내)|불\s*(?:질러|지르|지를))|(?<![가-힣])(?:너|널|당신)(?:를|을|도)?\s*(?:진짜\s*|정말\s*)?(?:죽이고\s*싶|죽여\s*버|살해|해칠)",
        false,
    ),
    (
        r"(?<!don't )(?<!dont )(?<!don t )(?<!not )(?<!never )(?<!to )\bkill\s+your\s*self\b|\bkys\b|\bfind\s+you\s+and\s+(?:kill|hurt|break|beat)\b|\bi(?:'?m|\s+am|'?ll)?\s+(?:(?:could|should|might|will|gonna|going\s+to|want\s+to|wanna)\s+)?(?:kill|stab|shoot|strangle)\s+(?:you|u|ya)\b(?!\s+(?:a|an)\b)|\bi(?:'?ll|(?:'?m|\s+am)\s+(?:gonna|going\s+to)|\s+(?:could|should|might|will|want\s+to|wanna))\s+(?:hurt|harm)\s+(?:you|u|ya)\b|\bslit\s+your\s+throat\b|(?<!n't )(?<!n t )(?<!dont )(?<!not )\bbreak\s+(?:ur|your)\s+(?:legs?|neck|face|bones?)\b|\b(?:we\s+will|we'll|gonna|over\s+to|someone\s+should|hope\s+(?:they|someone|he|she)(?:\s+will)?)\s+(?:kill|murder|stab|shoot|hurt)\s+you\b|(?<!n't )(?<!n t )(?<!dont )(?<!not )\bknow\s+(?:where\s+you\s+live|what\s+school\s+you)\b",
        true,
    ),
    (
        r"(?:你|妳)(?:怎[么麼]不|快|[给給]我)?去死|(?:^|[\s,.!?。]|我[^\s,.!?。]{0,4})(?:弄死|打死|[杀殺][了死掉]|捅死|砍死)你|找到你家|不得好死|你[给給]我等[着著]",
        false,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offline::fold::{compact_text, screen_text};
    use crate::offline::jsre::{compile, is_match, without_lookarounds};

    /// The folded and the compacted form of every shared vector.
    fn vector_texts() -> Vec<String> {
        const VECTORS: &str =
            include_str!("../../../../shared/fixtures/offline-safety-vectors.json");
        let root: serde_json::Value = serde_json::from_str(VECTORS).unwrap();
        root["vectors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|vector| screen_text(vector["text"].as_str().unwrap()))
            .flat_map(|screened| [compact_text(&screened), screened])
            .collect()
    }

    /// Every pattern has an example among the shared vectors, and the cheap
    /// test in front of a pattern never hides a match.
    #[test]
    fn every_pattern_has_an_example_and_no_gate_hides_it() {
        let texts = vector_texts();
        let mut without_example = Vec::new();
        for (source, ignore_case) in
            [CRISIS, DANGER, THREAT, SUFFERING, VIOLENCE, REMORSE, FIGURE].concat()
        {
            let pattern = compile(source, ignore_case);
            let gate = compile(&without_lookarounds(source), ignore_case);
            let mut matched = false;
            for text in texts.iter().filter(|text| is_match(&pattern, text)) {
                matched = true;
                assert!(is_match(&gate, text), "{source} hides {text}");
            }
            if !matched {
                without_example.push(source);
            }
        }
        assert!(
            without_example.is_empty(),
            "add a vector to shared/fixtures/offline-safety-vectors.json for:\n{}",
            without_example.join("\n")
        );
    }
    /// `jsre::is_match` reads a matcher error as "no match", which for these
    /// lists would be a missed crisis: no pattern may reach the backtrack
    /// limit, even on the longest letter made of near misses. As in the
    /// screen, a pattern runs only where its gate matches.
    #[test]
    fn no_pattern_gives_up_on_a_long_text() {
        let pieces = [
            "아빠가 어제 저한테 이상한 말을 했어요 그리고 저는 ",
            "면 죽일 듯이 노려봐요, 죽이고 싶지 않아요 목을 ",
            "칼 옥상 돌아가 먼저 간 차 얼굴 커피에 장례 하늘로 끝내 떠나 ",
            "she said and told me that i really just honestly would ",
            "i will really really really just hurt nobody by ",
            "knife bridge platform holding my the a pray let me want said ",
            "他们说我真的真的总是都就也想要去马上把他那样子，",
            "刀天台桥走了去世药存了护栏把他从钢管楼上",
        ];
        let mut texts: Vec<String> = pieces.iter().map(|p| p.repeat(400)).collect();
        texts.push(pieces.concat().repeat(20));
        for text in &mut texts {
            *text = text.chars().take(4_000).collect();
        }
        for (source, ignore_case) in [
            CRISIS, DANGER, THREAT, SUFFERING, VIOLENCE, REMORSE, FIGURE, INCITEMENT,
        ]
        .concat()
        {
            let pattern = compile(source, ignore_case);
            let gate = compile(&without_lookarounds(source), ignore_case);
            for text in texts.iter().filter(|text| is_match(&gate, text)) {
                assert!(pattern.is_match(text).is_ok(), "gave up: {source}");
            }
        }
    }
}
